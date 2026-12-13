//! The rules read from the files of the workspace rather than from `cargo metadata`: a
//! crate folder that `members` misses, and a `[patch]` or `[replace]` table.

use std::fs;
use std::path::Path;

use toml_edit::Document;

use super::{CrateInfo, Violation};
use crate::error::{XtaskError, escaped};
use crate::layout::crate_folders;

/// A crate folder that `members` does not list is never built and never checked.
pub(super) fn check_members(
    root: &Path,
    crates: &[CrateInfo],
) -> Result<Vec<Violation>, XtaskError> {
    Ok(crate_folders(root)?
        .into_iter()
        .filter(|folder| root.join(folder).join("Cargo.toml").is_file())
        .filter(|folder| !crates.iter().any(|c| c.dir == *folder))
        .map(|folder| Violation {
            krate: escaped(&folder),
            dependency: String::new(),
            rule: "not-a-member",
        })
        .collect())
}

/// Each file cargo takes a `[patch]` or `[replace]` from, with the root keys it may hold
/// them under.
const PATCH_KEYS: [(&str, &[&str]); 3] = [
    ("Cargo.toml", &["patch", "replace"]),
    (".cargo/config.toml", &["patch"]),
    // The name before `config.toml`: cargo still reads it, and ignores `config.toml` beside it.
    (".cargo/config", &["patch"]),
];

/// `[patch]` and `[replace]` swap a crate for other code without touching any dependency
/// line, so the allowlists cannot see them. Needing one is a decision for an ADR.
pub(super) fn check_patches(root: &Path) -> Result<Vec<Violation>, XtaskError> {
    let mut violations = Vec::new();
    for (file, names) in PATCH_KEYS {
        let path = root.join(file);
        if !path.is_file() {
            continue;
        }
        for key in root_keys(&path, names)? {
            violations.push(Violation {
                krate: file.to_owned(),
                dependency: key,
                rule: "no-patch",
            });
        }
    }
    Ok(violations)
}

/// The keys among `names` at the root of the TOML file at `path`, decoded. A parser, not a
/// line scan: a key is the same however it is written (a header, an array of tables, a
/// dotted key, an inline table, quoted, escaped, after a byte-order mark), and a line that
/// looks like a header inside a string or an array is none.
fn root_keys(path: &Path, names: &[&str]) -> Result<Vec<String>, XtaskError> {
    let text = fs::read_to_string(path).map_err(XtaskError::io(path))?;
    let document = Document::parse(text.as_str()).map_err(|error| XtaskError::Toml {
        path: path.to_path_buf(),
        line: error.span().map(|span| line_at(&text, span.start)),
    })?;
    Ok(document
        .as_table()
        .iter()
        .map(|(key, _)| key)
        .filter(|key| names.contains(key))
        .map(str::to_owned)
        .collect())
}

/// The line, counted from 1, that holds byte `offset` of `text`.
pub(crate) fn line_at(text: &str, offset: usize) -> usize {
    1 + text
        .as_bytes()
        .iter()
        .take(offset)
        .filter(|&&byte| byte == b'\n')
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `no-patch` reports in a folder whose one file is `file`, holding `text`.
    fn check(file: &str, text: &str) -> Result<Vec<String>, XtaskError> {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        Ok(check_patches(root.path())?
            .into_iter()
            .map(|v| v.to_string())
            .collect())
    }

    fn found(text: &str) -> Vec<String> {
        check("Cargo.toml", text).unwrap()
    }

    #[test]
    fn patch_and_replace_tables_are_found_in_each_toml_form() {
        let manifest = "patch.crates-io.uuid = { path = \"x\" }\n\n[package]\nname = \"x\"\n[patches]\n[workspace.patch]\n[ patch . \"https://github.com/example/fork\" ] # a fork\n[replace]\n\"uuid:1.0.0\" = { path = \"y\" }\n";
        assert_eq!(
            found(manifest),
            [
                "Cargo.toml: patch (no-patch)",
                "Cargo.toml: replace (no-patch)"
            ]
        );
    }

    #[test]
    fn a_key_spelled_with_an_escape_is_found_decoded() {
        assert_eq!(
            found(r#"["\u0070atch".crates-io]"#),
            ["Cargo.toml: patch (no-patch)"]
        );
    }

    #[test]
    fn a_header_after_a_byte_order_mark_is_found() {
        assert_eq!(
            found("\u{feff}[patch.crates-io]\n"),
            ["Cargo.toml: patch (no-patch)"]
        );
    }

    #[test]
    fn an_array_of_tables_and_an_inline_table_are_found() {
        assert_eq!(found("[[patch]]\n"), ["Cargo.toml: patch (no-patch)"]);
        assert_eq!(
            found("replace = { \"uuid:1.0.0\" = { path = \"y\" } }\n"),
            ["Cargo.toml: replace (no-patch)"]
        );
    }

    #[test]
    fn a_header_inside_a_multi_line_string_is_not_a_table() {
        assert_eq!(
            found("[package]\ndescription = \"\"\"\n[patch.crates-io]\n\"\"\"\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_header_like_array_inside_an_array_is_not_a_table() {
        assert_eq!(
            found("[package.metadata.x]\nnested = [\n  [\"patch\"],\n]\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_file_that_does_not_parse_is_an_error_at_its_line() {
        let error = check(
            ".cargo/config.toml",
            "[alias]\nxtask = \"run\"\n[patch.crates-io\n",
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.ends_with("/.cargo/config.toml:3: the file does not parse as TOML"),
            "{error}"
        );
    }

    /// The parser gives no place for a key nested past its limit, so the error names none.
    #[test]
    fn a_file_too_deep_to_parse_is_an_error_without_a_line() {
        let deep = format!("{} = 1\n", ["a"; 100].join("."));
        let error = check("Cargo.toml", &deep).unwrap_err().to_string();
        assert!(
            error.ends_with("/Cargo.toml: the file does not parse as TOML"),
            "{error}"
        );
    }
}
