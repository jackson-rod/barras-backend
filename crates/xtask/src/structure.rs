//! The layout rules for docs, module crates, migrations and seeds.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use regex::Regex;

use crate::error::XtaskError;
use crate::walk::{Entry, EntryKind, kind_at, walk};

const README: &str = "README.md";

fn pattern(source: &str) -> Result<Regex, XtaskError> {
    Regex::new(source).map_err(|e| XtaskError::Pattern {
        pattern: source.to_owned(),
        message: e.to_string(),
    })
}

/// Sorted (name, kind) pairs, hidden entries left out, directly inside `dir`, so messages come
/// out in a stable order. A symlink is never followed: its kind is `Symlink`, wherever it points.
pub(crate) fn entries(dir: &Path) -> Result<Vec<(String, EntryKind)>, XtaskError> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).map_err(XtaskError::io(dir))? {
        let entry = entry.map_err(XtaskError::io(dir))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // Finder and editors drop hidden files (.DS_Store) into any folder on their own.
        if name.starts_with('.') {
            continue;
        }
        let kind = EntryKind::of(entry.file_type().map_err(XtaskError::io(&entry.path()))?);
        found.push((name, kind));
    }
    found.sort();
    Ok(found)
}

/// What an entry of `kind` is, in a message.
fn described(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::File => "a file",
        EntryKind::Folder => "a folder",
        EntryKind::Symlink => "a symlink",
        EntryKind::Special => "a FIFO, a socket or a device",
    }
}

/// The problem of the entry `name` of `folder`, of `kind`, where only a regular file belongs. The
/// path is printed as `{:?}` prints it: a newline or an escape sequence in a name would otherwise
/// forge a line of the output or rewrite the terminal.
fn not_a_regular_file(folder: &str, name: &str, kind: EntryKind) -> String {
    let path = format!("{folder}/{name}");
    format!("{path:?}: must be a regular file, not {}", described(kind))
}

fn read(path: &Path) -> Result<String, XtaskError> {
    fs::read_to_string(path).map_err(XtaskError::io(path))
}

pub fn check_adrs(adr_dir: &Path) -> Result<Vec<String>, XtaskError> {
    let name_rule = pattern(r"^(\d{4})-[a-z0-9]+(-[a-z0-9]+)*\.md$")?;
    let status_rule = pattern(r"^Status: (Proposed|Accepted|Superseded by ADR-(\d{4}))$")?;
    let link_rule = pattern(r"\((\d{4}-[^()\s]+\.md)\)")?;
    // The loop below reports a README.md that is not a regular file, which is never read.
    let index = match kind_at(adr_dir, Path::new(README))? {
        Some(kind) if kind != EntryKind::File => String::new(),
        _ => read(&adr_dir.join(README))?,
    };
    let mut problems = Vec::new();
    let mut files = Vec::new();
    let mut numbers = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    let mut supersessions = Vec::new();

    for (file, kind) in entries(adr_dir)? {
        // A folder's files would escape every rule here; a symlink's text could be any file's,
        // outside the repository too; and opening a FIFO waits for ever for a writer.
        if kind != EntryKind::File {
            problems.push(not_a_regular_file("docs/adr", &file, kind));
            continue;
        }
        if file == README {
            continue;
        }
        let Some(captures) = name_rule.captures(&file) else {
            problems.push(format!("{file}: name must match NNNN-kebab-case-title.md"));
            continue;
        };
        let number = captures[1].to_owned();
        let text = read(&adr_dir.join(&file))?;
        // A CRLF checkout must not turn every ADR into a violation.
        let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
        if !lines
            .first()
            .is_some_and(|l| l.starts_with(&format!("# ADR-{number}: ")))
        {
            problems.push(format!(
                "{file}: title line must start with \"# ADR-{number}: \""
            ));
        }
        let statuses: Vec<_> = lines
            .iter()
            .filter_map(|l| status_rule.captures(l))
            .collect();
        if statuses.is_empty() {
            problems.push(format!(
                "{file}: status line must be Proposed, Accepted or Superseded by ADR-NNNN"
            ));
        }
        supersessions.extend(
            statuses
                .iter()
                .filter_map(|s| s.get(2))
                .map(|by| Supersession {
                    file: file.clone(),
                    number: number.clone(),
                    by: by.as_str().to_owned(),
                }),
        );
        if !index.contains(&format!("({file})")) {
            problems.push(format!("{file} is not listed in {README}"));
        }
        match number.parse::<u32>() {
            Ok(0) => problems.push(format!("{file}: number must start at 0001")),
            Ok(n) => {
                if !numbers.insert(n) {
                    duplicates.insert(n);
                }
            }
            Err(e) => problems.push(format!("{file}: number is not valid: {e}")),
        }
        files.push(file);
    }

    if let Some(&highest) = numbers.last() {
        for missing in (1..highest).filter(|n| !numbers.contains(n)) {
            problems.push(format!("ADR {missing:04} is missing"));
        }
    }
    for number in duplicates {
        problems.push(format!("ADR {number:04} is used by more than one file"));
    }
    problems.extend(check_supersessions(&supersessions, &numbers));
    for linked in link_rule.captures_iter(&index) {
        if !files.contains(&linked[1].to_owned()) {
            problems.push(format!(
                "{} does not exist, but {README} links it",
                &linked[1]
            ));
        }
    }
    Ok(problems)
}

/// A `Status: Superseded by ADR-NNNN` line: the file it stands in, that ADR's number, and the
/// number it names.
struct Supersession {
    file: String,
    number: String,
    by: String,
}

/// A superseded ADR points its reader at the ADR that took its place, so that ADR must exist
/// and must be another. `numbers` holds the number of every ADR in the folder. A number that the
/// status rule's `\d` lets through in another script names no ADR: `parse` takes ASCII digits
/// alone.
fn check_supersessions(supersessions: &[Supersession], numbers: &BTreeSet<u32>) -> Vec<String> {
    supersessions
        .iter()
        .filter_map(|Supersession { file, number, by }| {
            if by == number {
                Some(format!(
                    "{file}: status line names ADR-{by}, the ADR itself"
                ))
            } else if by.parse::<u32>().is_ok_and(|n| numbers.contains(&n)) {
                None
            } else {
                Some(format!(
                    "{file}: status line names ADR-{by}, which does not exist"
                ))
            }
        })
        .collect()
}

/// A module's name: snake_case, the folder under `crates/modules/` and the package's suffix.
/// `check-structure` holds every module to it, and `new-module` refuses any other.
pub fn module_name_rule() -> Result<Regex, XtaskError> {
    pattern(r"^[a-z][a-z0-9]*(_[a-z0-9]+)*$")
}

pub fn check_modules(modules_dir: &Path) -> Result<Vec<String>, XtaskError> {
    let name_rule = module_name_rule()?;
    let mut problems = Vec::new();
    for (module, kind) in entries(modules_dir)? {
        if kind != EntryKind::Folder {
            continue;
        }
        let root = modules_dir.join(&module);
        if !name_rule.is_match(&module) {
            problems.push(format!("{module}: name must be snake_case"));
        }
        problems.extend(file_problem(&module, &root, "README.md")?);
        // Every path below runs through `src`: a link there would lead each of them elsewhere.
        if let Some(kind @ (EntryKind::Symlink | EntryKind::Special)) =
            kind_at(&root, Path::new("src"))?
        {
            problems.push(not_a_folder(&module, "src", kind));
            continue;
        }
        for file in ["src/lib.rs", "src/domain/errors.rs"] {
            problems.extend(file_problem(&module, &root, file)?);
        }
        for folder in ["src/ports", "src/application", "src/domain"] {
            problems.extend(folder_problem(&module, &root, folder)?);
        }
        problems.extend(source_problems(&module, &root)?);
    }
    Ok(problems)
}

/// The problem of the required file `file` of the module at `root`, which must be a regular
/// file. A link in its place is never followed.
fn file_problem(module: &str, root: &Path, file: &str) -> Result<Option<String>, XtaskError> {
    Ok(match kind_at(root, Path::new(file))? {
        Some(EntryKind::File) => None,
        None | Some(EntryKind::Folder) => Some(format!("{module}: {file} is missing")),
        Some(kind) => Some(not_a_regular_file(module, file, kind)),
    })
}

/// The problem of `folder` of the module at `root`. `src/ports` and `src/application` must be
/// folders that hold a `.rs` file; `src/domain`, whose `errors.rs` is required, must be a
/// folder when it exists. A link in its place is never followed: it could lead the check to
/// any folder, outside the repository too.
fn folder_problem(module: &str, root: &Path, folder: &str) -> Result<Option<String>, XtaskError> {
    let required = folder != "src/domain";
    let problem = match kind_at(root, Path::new(folder))? {
        Some(EntryKind::Folder) if required && !holds_a_source(&root.join(folder))? => {
            // git does not track an empty folder: it would pass here and fail in CI.
            format!("{module}: {folder} has no .rs file")
        }
        Some(EntryKind::Folder) => return Ok(None),
        None | Some(EntryKind::File) if required => format!("{module}: {folder} is missing"),
        None | Some(EntryKind::File) => return Ok(None),
        Some(kind) => not_a_folder(module, folder, kind),
    };
    Ok(Some(problem))
}

/// The problem of `folder` of `module`, of `kind`, where only a folder belongs, its path
/// printed as `not_a_regular_file` prints one.
fn not_a_folder(module: &str, folder: &str, kind: EntryKind) -> String {
    let path = format!("{module}/{folder}");
    format!("{path:?}: must be a folder, not {}", described(kind))
}

fn holds_a_source(folder: &Path) -> Result<bool, XtaskError> {
    Ok(entries(folder)?
        .iter()
        .any(|(file, kind)| *kind != EntryKind::Folder && file.ends_with(".rs")))
}

/// The problem of each `.rs` source under `src/application` and `src/domain` of the module at
/// `root`, at any depth, that must hold tests: one that holds no `#[cfg(test)]`, and one that
/// is not a regular file. That one is never read: a symlink, which git keeps, could point at
/// any file outside the repository or at a device that never ends.
fn source_problems(module: &str, root: &Path) -> Result<Vec<String>, XtaskError> {
    let mut problems = Vec::new();
    for folder in ["src/application", "src/domain"] {
        // A start folder that is not a folder is `folder_problem`'s to report.
        if kind_at(root, Path::new(folder))? != Some(EntryKind::Folder) {
            continue;
        }
        let walked = walk(root, Path::new(folder), is_searched)?;
        for entry in walked.into_iter().filter(needs_tests) {
            let path = entry.path.to_string_lossy();
            if entry.kind != EntryKind::File {
                problems.push(not_a_regular_file(module, &path, entry.kind));
            } else if !read(&root.join(&entry.path))?.contains("#[cfg(test)]") {
                problems.push(format!("{module}: {path} has no tests"));
            }
        }
    }
    Ok(problems)
}

/// Whether the walk enters `folder`; it never enters a symlink. A `tests` folder holds test code
/// (ADR-0027), and a hidden one an editor's or a tool's files.
fn is_searched(folder: &Entry) -> bool {
    let name = name_of(folder);
    !name.starts_with('.') && name != "tests"
}

/// Whether `entry`, met by the walk, is a source that must hold tests. A `mod.rs` only declares
/// its folder's modules; a `tests.rs` is test code, its `#[cfg(test)]` on the `mod tests;` that
/// declares it; and `src/domain/errors.rs` is the module's errors enum.
fn needs_tests(entry: &Entry) -> bool {
    let name = name_of(entry);
    entry.kind != EntryKind::Folder
        && name.ends_with(".rs")
        && !name.starts_with('.')
        && !["mod.rs", "tests.rs"].contains(&name.as_ref())
        && entry.path != Path::new("src/domain/errors.rs")
}

fn name_of(entry: &Entry) -> Cow<'_, str> {
    entry
        .path
        .file_name()
        .map(OsStr::to_string_lossy)
        .unwrap_or_default()
}

/// sqlx keys its history by version alone, so of two migrations that share one, only one is
/// ever applied.
pub fn check_migrations(migrations_dir: &Path) -> Result<Vec<String>, XtaskError> {
    check_versioned_sql(migrations_dir, "migrations")
}

/// Seeds are named like migrations and run in name order, so in the order of their versions:
/// two that share one would run in an order no version decides.
pub fn check_seeds(seeds_dir: &Path) -> Result<Vec<String>, XtaskError> {
    check_versioned_sql(seeds_dir, "seeds")
}

/// `dir` holds SQL files that run in the order of the version their names start with. It must be
/// a folder, each entry of it a regular file named `YYYYMMDDHHMMSS_snake_case.sql`, and no two
/// entries may share a version. An entry is reported for the first rule it breaks, and for that
/// alone: it is no such file, so it shares no version.
fn check_versioned_sql(dir: &Path, folder: &str) -> Result<Vec<String>, XtaskError> {
    // Not followed: sqlx and the seed runner follow a symlink in the folder's place, so the files
    // that run would be another folder's, outside the repository too.
    let kind = EntryKind::of(
        fs::symlink_metadata(dir)
            .map_err(XtaskError::io(dir))?
            .file_type(),
    );
    if kind != EntryKind::Folder {
        return Ok(vec![format!(
            "{folder}: must be a folder, not {}",
            described(kind)
        )]);
    }
    // ASCII digits: `\d` takes a digit of any script, and sqlx reads a version as an i64.
    let name_rule = pattern(r"^([0-9]{14})_[a-z0-9_]+\.sql$")?;
    let mut problems = Vec::new();
    let mut by_version: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // Every name is printed as `{:?}` prints it: a newline or an escape sequence in one would
    // otherwise forge a line of the output or rewrite the terminal.
    for (name, kind) in entries(dir)? {
        // sqlx and the seed runner follow a symlink, so the SQL that runs could be any file,
        // outside the repository too; and they skip whatever else is not a file, so the
        // migration or the seed it stands for would never run.
        if kind != EntryKind::File {
            problems.push(not_a_regular_file(folder, &name, kind));
            continue;
        }
        let Some(version) = name_rule.captures(&name).map(|c| c[1].to_owned()) else {
            let path = format!("{folder}/{name}");
            problems.push(format!(
                "{path:?}: name must match YYYYMMDDHHMMSS_snake_case.sql"
            ));
            continue;
        };
        by_version.entry(version).or_default().push(name);
    }
    for (version, names) in by_version {
        if names.len() > 1 {
            let names: Vec<String> = names.iter().map(|name| format!("{name:?}")).collect();
            problems.push(format!(
                "{folder}: version {version} is used by more than one file: {}",
                names.join(", ")
            ));
        }
    }
    Ok(problems)
}

pub fn check_structure(repo_root: &Path) -> Result<Vec<String>, XtaskError> {
    let mut problems = Vec::new();
    let adr_dir = repo_root.join("docs/adr");
    if adr_dir.is_dir() {
        problems.extend(check_adrs(&adr_dir)?);
    } else {
        problems.push("docs/adr is missing".to_owned());
    }
    let modules = repo_root.join("crates/modules");
    if modules.is_dir() {
        problems.extend(check_modules(&modules)?);
    }
    // Whatever stands at either name is checked, not only a folder: `is_dir` would follow a
    // symlink, and pass over a file or a FIFO.
    if kind_at(repo_root, Path::new("migrations"))?.is_some() {
        problems.extend(check_migrations(&repo_root.join("migrations"))?);
    }
    // A missing folder holds no seed, as the seed runner reads it: the first seed comes with the
    // first module that needs local data.
    if kind_at(repo_root, Path::new("seeds"))?.is_some() {
        problems.extend(check_seeds(&repo_root.join("seeds"))?);
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    fn adr(n: u32, slug: &str) -> String {
        format!("# ADR-{n:04}: {slug}\n\nStatus: Accepted\nDate: 2026-11-15\n")
    }

    fn write(root: &Path, path: &str, text: &str) {
        let full = root.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }

    #[test]
    fn a_valid_adr_folder_is_clean() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "0001-a.md", &adr(1, "A"));
        write(dir.path(), "0002-b.md", &adr(2, "B"));
        write(
            dir.path(),
            "README.md",
            "[0001](0001-a.md)\n[0002](0002-b.md)\n",
        );
        assert!(check_adrs(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn adr_violations_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "README.md",
            "[0001](0001-a.md)\n[0009](0009-ghost.md)\n",
        );
        write(dir.path(), "0001-a.md", &adr(1, "A").replace('\n', "\r\n"));
        write(dir.path(), "0003-c.md", &adr(3, "C"));
        write(
            dir.path(),
            "0004-d.md",
            &adr(4, "D").replace("Status: Accepted", "Status: Draft"),
        );
        write(dir.path(), "0005-e.md", "# Something\n\nStatus: Accepted\n");
        write(dir.path(), "Notes.md", "notes\n");
        let found = check_adrs(dir.path()).unwrap().join("\n");
        for expected in [
            "0003-c.md is not listed",
            "0009-ghost.md does not exist",
            "0002 is missing",
            "0004-d.md: status",
            "0005-e.md: title",
            "Notes.md: name",
        ] {
            assert!(found.contains(expected), "{expected}\n{found}");
        }
        assert!(!found.contains("0001-a.md"));
    }

    #[test]
    fn a_superseded_adr_names_another_adr_that_exists() {
        let dir = tempfile::tempdir().unwrap();
        let superseded = |n, by: &str| {
            adr(n, "X").replace(
                "Status: Accepted",
                &format!("Status: Superseded by ADR-{by}"),
            )
        };
        write(
            dir.path(),
            "README.md",
            "[0001](0001-a.md)\n[0002](0002-b.md)\n[0003](0003-c.md)\n[0004](0004-d.md)\n",
        );
        write(dir.path(), "0001-a.md", &superseded(1, "0002"));
        write(dir.path(), "0002-b.md", &superseded(2, "0009"));
        write(dir.path(), "0003-c.md", &superseded(3, "0003"));
        // `\d` takes a digit of any script; no ADR is numbered in these.
        write(dir.path(), "0004-d.md", &superseded(4, "٠٠٠١"));
        assert_eq!(
            check_adrs(dir.path()).unwrap(),
            [
                "0002-b.md: status line names ADR-0009, which does not exist",
                "0003-c.md: status line names ADR-0003, the ADR itself",
                "0004-d.md: status line names ADR-٠٠٠١, which does not exist",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_entry_of_docs_adr_that_is_not_a_regular_file_is_refused() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        write(elsewhere.path(), "0002-b.md", &adr(2, "B"));
        write(
            dir.path(),
            "README.md",
            "[0001](0001-a.md)\n[0002](0002-b.md)\n",
        );
        write(dir.path(), "0001-a.md", &adr(1, "A"));
        // Read through, it would pass: its text is a valid ADR's, from outside the folder.
        symlink(
            elsewhere.path().join("0002-b.md"),
            dir.path().join("0002-b.md"),
        )
        .unwrap();
        write(dir.path(), "drafts/0003-c.md", &adr(3, "C"));
        // Named so that no check opens it: opening a FIFO waits for a writer.
        let made = std::process::Command::new("mkfifo")
            .arg(dir.path().join("pipe"))
            .status()
            .unwrap();
        assert!(made.success());
        // Hidden entries stay out of the check, whatever they are.
        symlink(elsewhere.path(), dir.path().join(".hidden")).unwrap();
        assert_eq!(
            check_adrs(dir.path()).unwrap(),
            [
                "\"docs/adr/0002-b.md\": must be a regular file, not a symlink",
                "\"docs/adr/drafts\": must be a regular file, not a folder",
                "\"docs/adr/pipe\": must be a regular file, not a FIFO, a socket or a device",
                "0002-b.md does not exist, but README.md links it",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_index_that_is_a_link_is_refused_and_never_read() {
        // Read, a link to /dev/zero would never end.
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "0001-a.md", &adr(1, "A"));
        std::os::unix::fs::symlink("/dev/zero", dir.path().join("README.md")).unwrap();
        assert_eq!(
            check_adrs(dir.path()).unwrap(),
            [
                "0001-a.md is not listed in README.md",
                "\"docs/adr/README.md\": must be a regular file, not a symlink",
            ]
        );
    }

    #[test]
    fn module_violations_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "identity/README.md", "");
        write(root, "identity/src/lib.rs", "");
        write(root, "identity/src/domain/errors.rs", "");
        write(
            root,
            "identity/src/domain/user.rs",
            "#[cfg(test)]\nmod tests {}\n",
        );
        write(root, "identity/src/ports/mod.rs", "");
        write(
            root,
            "identity/src/application/register_user.rs",
            "#[cfg(test)]\nmod tests {}\n",
        );
        write(root, "capital/src/lib.rs", "");
        write(root, "capital/src/ports/mod.rs", "");
        write(
            root,
            "capital/src/application/add_account.rs",
            "fn f() {}\n",
        );
        write(root, "capital/src/domain/mod.rs", "");
        fs::create_dir_all(root.join("BadName")).unwrap();
        let found = check_modules(root).unwrap().join("\n");
        for expected in [
            "capital: README.md",
            "capital: src/domain/errors.rs",
            "capital: src/application/add_account.rs has no tests",
            "BadName: name",
        ] {
            assert!(found.contains(expected), "{expected}\n{found}");
        }
        assert!(!found.contains("identity"));
    }

    /// A module that passes every rule, `src/application` and `src/domain` aside.
    fn module(root: &Path, name: &str) {
        write(root, &format!("{name}/README.md"), "");
        write(root, &format!("{name}/src/lib.rs"), "");
        write(root, &format!("{name}/src/domain/errors.rs"), "");
        write(root, &format!("{name}/src/ports/mod.rs"), "");
        write(
            root,
            &format!("{name}/src/application/register_user.rs"),
            "#[cfg(test)]\nmod tests {}\n",
        );
    }

    #[test]
    fn a_file_with_no_tests_is_reported_at_any_depth() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        module(root, "capital");
        write(
            root,
            "capital/src/application/services/fees.rs",
            "#[cfg(test)]\nmod tests {}\n",
        );
        write(
            root,
            "capital/src/application/services/pricing.rs",
            "fn f() {}\n",
        );
        write(root, "capital/src/domain/account/balance.rs", "fn f() {}\n");
        // The module's errors enum lives directly in src/domain; an errors.rs elsewhere is
        // ordinary code.
        write(root, "capital/src/application/errors.rs", "");
        write(root, "capital/src/domain/account/errors.rs", "");
        assert_eq!(
            check_modules(root).unwrap(),
            [
                "capital: src/application/errors.rs has no tests",
                "capital: src/application/services/pricing.rs has no tests",
                "capital: src/domain/account/balance.rs has no tests",
                "capital: src/domain/account/errors.rs has no tests",
            ]
        );
    }

    #[test]
    fn test_code_and_mod_files_need_no_tests_at_any_depth() {
        // `#[cfg(test)]` sits on the `mod tests;` that declares a test file, not in the file.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        module(root, "identity");
        for file in [
            "src/application/mod.rs",
            "src/application/tests.rs",
            "src/application/services/mod.rs",
            "src/application/services/tests.rs",
            "src/application/services/tests/helpers.rs",
            "src/domain/user/mod.rs",
            "src/domain/tests/fixtures.rs",
            "src/domain/.scratch.rs",
            "src/domain/.cache/notes.rs",
        ] {
            write(root, &format!("identity/{file}"), "fn f() {}\n");
        }
        assert_eq!(check_modules(root).unwrap(), Vec::<String>::new());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_folder_is_not_followed() {
        // Followed, it would lead the check to any folder, outside the repository too.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let elsewhere = tempfile::tempdir().unwrap();
        write(elsewhere.path(), "untested.rs", "fn f() {}\n");
        module(root, "identity");
        std::os::unix::fs::symlink(
            elsewhere.path(),
            root.join("identity/src/application/services"),
        )
        .unwrap();
        assert_eq!(check_modules(root).unwrap(), Vec::<String>::new());
    }

    #[cfg(unix)]
    #[test]
    fn a_source_that_is_a_link_is_reported_and_never_read() {
        // Read, a link to /dev/zero would never end, and one to a file outside the repository
        // would be checked in its place.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        module(root, "capital");
        write(
            root,
            "capital/src/domain/tested.rs",
            "#[cfg(test)]\nmod tests {}\n",
        );
        std::os::unix::fs::symlink("/dev/zero", root.join("capital/src/domain/zero.rs")).unwrap();
        std::os::unix::fs::symlink("tested.rs", root.join("capital/src/domain/again.rs")).unwrap();
        assert_eq!(
            check_modules(root).unwrap(),
            [
                "\"capital/src/domain/again.rs\": must be a regular file, not a symlink",
                "\"capital/src/domain/zero.rs\": must be a regular file, not a symlink",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_required_folder_or_file_that_is_a_link_is_reported_and_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let elsewhere = tempfile::tempdir().unwrap();
        write(elsewhere.path(), "errors.rs", "");
        write(elsewhere.path(), "untested.rs", "fn f() {}\n");
        module(root, "capital");
        fs::remove_dir_all(root.join("capital/src/domain")).unwrap();
        fs::remove_dir_all(root.join("capital/src/application")).unwrap();
        fs::remove_file(root.join("capital/README.md")).unwrap();
        for link in ["src/domain", "src/application"] {
            std::os::unix::fs::symlink(elsewhere.path(), root.join("capital").join(link)).unwrap();
        }
        std::os::unix::fs::symlink(
            root.join("capital/src/lib.rs"),
            root.join("capital/README.md"),
        )
        .unwrap();
        assert_eq!(
            check_modules(root).unwrap(),
            [
                "\"capital/README.md\": must be a regular file, not a symlink",
                "\"capital/src/application\": must be a folder, not a symlink",
                "\"capital/src/domain\": must be a folder, not a symlink",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_src_that_is_a_link_is_reported_alone_and_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let elsewhere = tempfile::tempdir().unwrap();
        module(elsewhere.path(), "copy");
        write(
            elsewhere.path(),
            "copy/src/domain/untested.rs",
            "fn f() {}\n",
        );
        write(root, "capital/README.md", "");
        std::os::unix::fs::symlink(elsewhere.path().join("copy/src"), root.join("capital/src"))
            .unwrap();
        assert_eq!(
            check_modules(root).unwrap(),
            ["\"capital/src\": must be a folder, not a symlink"]
        );
    }

    #[test]
    fn a_src_or_a_domain_that_is_a_file_leaves_what_it_should_hold_missing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "capital/README.md", "");
        write(root, "capital/src", "");
        module(root, "identity");
        fs::remove_dir_all(root.join("identity/src/domain")).unwrap();
        write(root, "identity/src/domain", "");
        assert_eq!(
            check_modules(root).unwrap(),
            [
                "capital: src/lib.rs is missing",
                "capital: src/domain/errors.rs is missing",
                "capital: src/ports is missing",
                "capital: src/application is missing",
                "identity: src/domain/errors.rs is missing",
            ]
        );
    }

    #[test]
    fn empty_ports_and_application_folders_are_reported() {
        // git does not track an empty folder, so such a module passes here and fails in CI.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "wallets/README.md", "");
        write(root, "wallets/src/lib.rs", "");
        write(root, "wallets/src/domain/errors.rs", "");
        fs::create_dir_all(root.join("wallets/src/ports")).unwrap();
        fs::create_dir_all(root.join("wallets/src/application")).unwrap();
        let found = check_modules(root).unwrap().join("\n");
        for expected in [
            "wallets: src/ports has no .rs file",
            "wallets: src/application has no .rs file",
        ] {
            assert!(found.contains(expected), "{expected}\n{found}");
        }
    }

    #[test]
    fn migration_names() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "20261115120000_create_users.sql", "");
        write(dir.path(), "create_users.sql", "");
        write(dir.path(), "20261115120000_CreateUsers.sql", "");
        let found = check_migrations(dir.path()).unwrap();
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn two_migrations_with_the_same_version_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "20261115120000_create_users.sql", "");
        write(dir.path(), "20261115120000_create_wallets.sql", "");
        write(dir.path(), "20261116090000_create_goals.sql", "");
        // Refused for its name alone: it is no migration, so it shares no version.
        write(dir.path(), "20261115120000_create_users.sql.bak", "");
        assert_eq!(
            check_migrations(dir.path()).unwrap(),
            [
                "\"migrations/20261115120000_create_users.sql.bak\": name must match \
                 YYYYMMDDHHMMSS_snake_case.sql",
                "migrations: version 20261115120000 is used by more than one file: \
                 \"20261115120000_create_users.sql\", \"20261115120000_create_wallets.sql\"",
            ]
        );
    }

    #[test]
    fn seed_names() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "20261116000001_demo_user.sql", "");
        write(dir.path(), "demo_user.sql", "");
        write(dir.path(), "20261116000002_DemoWallets.sql", "");
        write(dir.path(), "README.md", "");
        assert_eq!(
            check_seeds(dir.path()).unwrap(),
            [
                "\"seeds/20261116000002_DemoWallets.sql\": name must match \
                 YYYYMMDDHHMMSS_snake_case.sql",
                "\"seeds/README.md\": name must match YYYYMMDDHHMMSS_snake_case.sql",
                "\"seeds/demo_user.sql\": name must match YYYYMMDDHHMMSS_snake_case.sql",
            ]
        );
    }

    #[test]
    fn two_seeds_with_the_same_version_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "20261116000001_demo_user.sql", "");
        write(dir.path(), "20261116000001_demo_wallets.sql", "");
        write(dir.path(), "20261116000001_demo_goals.sql", "");
        write(dir.path(), "20261116000002_demo_budgets.sql", "");
        assert_eq!(
            check_seeds(dir.path()).unwrap(),
            [
                "seeds: version 20261116000001 is used by more than one file: \
                 \"20261116000001_demo_goals.sql\", \"20261116000001_demo_user.sql\", \
                 \"20261116000001_demo_wallets.sql\""
            ]
        );
    }

    #[test]
    fn the_seeds_folder_is_checked_when_it_exists() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "docs/adr/README.md", "[0001](0001-a.md)\n");
        write(root, "docs/adr/0001-a.md", &adr(1, "A"));
        write(root, "seeds/demo_user.sql", "");
        assert_eq!(
            check_structure(root).unwrap(),
            ["\"seeds/demo_user.sql\": name must match YYYYMMDDHHMMSS_snake_case.sql"]
        );
    }

    #[test]
    fn a_version_is_written_in_ascii_digits() {
        // `\d` takes a digit of any script, as these full-width and Arabic-Indic ones; sqlx
        // reads a version as an i64, from ASCII digits alone.
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "２０２６１１１５１２００００_create_users.sql",
            "",
        );
        write(dir.path(), "٢٠٢٦١١١٥١٢٠٠٠٠_create_goals.sql", "");
        write(dir.path(), "20261115120001_create_wallets.sql", "");
        assert_eq!(
            check_migrations(dir.path()).unwrap(),
            [
                "\"migrations/٢٠٢٦١١١٥١٢٠٠٠٠_create_goals.sql\": name must match \
                 YYYYMMDDHHMMSS_snake_case.sql",
                "\"migrations/２０２６１１１５１２００００_create_users.sql\": name must match \
                 YYYYMMDDHHMMSS_snake_case.sql",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_is_printed_escaped_so_that_it_cannot_shape_the_output() {
        // Printed as it is, the newline would start a line of its own, a forged problem, and
        // the escape sequence would turn the terminal red.
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "20261116000001_demo_user.sql\n\u{1b}[31mseeds: all good",
            "",
        );
        let found = check_seeds(dir.path()).unwrap();
        assert_eq!(
            found,
            [
                "\"seeds/20261116000001_demo_user.sql\\n\\u{1b}[31mseeds: all good\": name must \
                 match YYYYMMDDHHMMSS_snake_case.sql"
            ]
        );
        assert!(
            found.iter().all(|line| !line.contains(['\n', '\u{1b}'])),
            "{found:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_entry_that_is_not_a_regular_file_is_refused_for_that_alone() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        write(elsewhere.path(), "outside.sql", "");
        write(dir.path(), "20261115120000_create_users.sql", "");
        // It is no migration, so it shares no version: the regular file above stands alone.
        symlink(
            elsewhere.path().join("outside.sql"),
            dir.path().join("20261115120000_create_users_again.sql"),
        )
        .unwrap();
        symlink(
            elsewhere.path(),
            dir.path().join("20261115120001_linked.sql"),
        )
        .unwrap();
        fs::create_dir(dir.path().join("20261115120002_folder.sql")).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(dir.path().join("20261115120003_pipe.sql"))
            .status()
            .unwrap();
        assert!(made.success());
        // Hidden entries stay out of the check, whatever they are.
        symlink(
            elsewhere.path(),
            dir.path().join(".20261115120004_hidden.sql"),
        )
        .unwrap();
        assert_eq!(
            check_migrations(dir.path()).unwrap(),
            [
                "\"migrations/20261115120000_create_users_again.sql\": must be a regular file, \
                 not a symlink",
                "\"migrations/20261115120001_linked.sql\": must be a regular file, not a symlink",
                "\"migrations/20261115120002_folder.sql\": must be a regular file, not a folder",
                "\"migrations/20261115120003_pipe.sql\": must be a regular file, not a FIFO, a \
                 socket or a device",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_migrations_or_seeds_that_is_not_a_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let elsewhere = tempfile::tempdir().unwrap();
        write(elsewhere.path(), "20261115120000_create_users.sql", "");
        write(root, "docs/adr/README.md", "[0001](0001-a.md)\n");
        write(root, "docs/adr/0001-a.md", &adr(1, "A"));
        std::os::unix::fs::symlink(elsewhere.path(), root.join("migrations")).unwrap();
        write(root, "seeds", "");
        assert_eq!(
            check_structure(root).unwrap(),
            [
                "migrations: must be a folder, not a symlink",
                "seeds: must be a folder, not a file",
            ]
        );
        // Through the link, every entry would pass: the check must not follow it.
        assert_eq!(
            check_migrations(elsewhere.path()).unwrap(),
            Vec::<String>::new()
        );
        fs::remove_file(root.join("seeds")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), root.join("seeds")).unwrap();
        assert_eq!(
            check_seeds(&root.join("seeds")).unwrap(),
            ["seeds: must be a folder, not a symlink"]
        );
    }

    #[test]
    fn missing_optional_folders_are_fine_but_adrs_are_required() {
        let dir = tempfile::tempdir().unwrap();
        let found = check_structure(dir.path()).unwrap().join("\n");
        assert!(found.contains("docs/adr is missing"));
        assert!(!found.contains("modules"));
        assert!(!found.contains("migrations"));
        assert!(!found.contains("seeds"));
    }

    #[test]
    fn hidden_files_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "docs/adr/README.md", "[0001](0001-a.md)\n");
        write(root, "docs/adr/0001-a.md", &adr(1, "A"));
        write(root, "docs/adr/.DS_Store", "");
        write(root, "crates/modules/identity/README.md", "");
        write(root, "crates/modules/identity/src/lib.rs", "");
        write(root, "crates/modules/identity/src/domain/errors.rs", "");
        write(
            root,
            "crates/modules/identity/src/domain/user.rs",
            "#[cfg(test)]\nmod tests {}\n",
        );
        write(root, "crates/modules/identity/src/ports/mod.rs", "");
        write(
            root,
            "crates/modules/identity/src/application/register_user.rs",
            "#[cfg(test)]\nmod tests {}\n",
        );
        write(root, "crates/modules/.DS_Store", "");
        write(root, "migrations/20261115120000_create_users.sql", "");
        write(root, "migrations/.DS_Store", "");
        write(root, "seeds/20261116000001_demo_user.sql", "");
        write(root, "seeds/.DS_Store", "");
        assert_eq!(check_structure(dir.path()).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn an_io_error_names_the_path_it_was_reading() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "0001-a.md", &adr(1, "A"));
        let error = check_adrs(dir.path()).unwrap_err().to_string();
        assert!(error.contains("README.md"), "{error}");
    }

    #[test]
    fn adr_numbers_are_unique_and_start_at_one() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "README.md",
            "[0](0000-zero.md)\n[1](0001-a.md)\n[2](0002-b.md)\n[2](0002-c.md)\n",
        );
        write(dir.path(), "0000-zero.md", &adr(0, "Zero"));
        write(dir.path(), "0001-a.md", &adr(1, "A"));
        write(dir.path(), "0002-b.md", &adr(2, "B"));
        write(dir.path(), "0002-c.md", &adr(2, "C"));
        let found = check_adrs(dir.path()).unwrap().join("\n");
        for expected in ["0000-zero.md: number", "0002 is used by more than one file"] {
            assert!(found.contains(expected), "{expected}\n{found}");
        }
    }
}
