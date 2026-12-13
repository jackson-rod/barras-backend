//! `new-module`: a module crate generated with the anatomy the checks require, its example
//! tested, and listed in the root manifest.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use toml_edit::{Array, DocumentMut, Item, Table, Value};

use crate::arch::line_at;
use crate::error::XtaskError;
use crate::structure::module_name_rule;
use crate::walk::kind_at;

/// Each file of a new module: its path in the module's folder, and its template, where
/// `{{module}}`, `{{Module}}` and `{{MODULE}}` stand for the name as written, in PascalCase and
/// in upper case.
const TEMPLATES: [(&str, &str); 9] = [
    (
        "README.md",
        include_str!("../templates/module/README.md.tmpl"),
    ),
    (
        "Cargo.toml",
        include_str!("../templates/module/Cargo.toml.tmpl"),
    ),
    (
        "src/lib.rs",
        include_str!("../templates/module/src/lib.rs.tmpl"),
    ),
    (
        "src/domain/mod.rs",
        include_str!("../templates/module/src/domain/mod.rs.tmpl"),
    ),
    (
        "src/domain/errors.rs",
        include_str!("../templates/module/src/domain/errors.rs.tmpl"),
    ),
    (
        "src/ports/mod.rs",
        include_str!("../templates/module/src/ports/mod.rs.tmpl"),
    ),
    (
        "src/ports/example_source.rs",
        include_str!("../templates/module/src/ports/example_source.rs.tmpl"),
    ),
    (
        "src/application/mod.rs",
        include_str!("../templates/module/src/application/mod.rs.tmpl"),
    ),
    (
        "src/application/get_example.rs",
        include_str!("../templates/module/src/application/get_example.rs.tmpl"),
    ),
];

/// The two-space indent of the root manifest's arrays, one group of members to a line.
const NEW_LINE: &str = "\n  ";

/// Writes the module `name` under `root/crates/modules/` and lists it in the root manifest's
/// `members` and `default-members`, every other byte of the manifest kept. The first crate that
/// takes the module declares it in `[workspace.dependencies]`: cargo warns on a workspace
/// dependency no member takes, which fails `just lint`. Answers the paths it wrote, relative to `root`, the manifest last. Writes nothing when
/// the name is not snake_case, the module's folder exists, or the manifest cannot take it.
pub fn new_module(root: &Path, name: &str) -> Result<Vec<PathBuf>, XtaskError> {
    let folder = free_folder(root, name)?;
    let manifest_path = root.join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path).map_err(XtaskError::io(&manifest_path))?;
    let manifest =
        with_module(&manifest, name).map_err(|problem| problem.of_manifest(&manifest_path))?;
    let mut written = Vec::new();
    for (file, template) in TEMPLATES {
        let path = folder.join(file);
        write_new(&root.join(&path), &filled(template, name))?;
        written.push(path);
    }
    fs::write(&manifest_path, manifest).map_err(XtaskError::io(&manifest_path))?;
    written.push(PathBuf::from("Cargo.toml"));
    Ok(written)
}

/// The folder of the module `name`, relative to `root`, when the name is snake_case and nothing
/// is there yet.
fn free_folder(root: &Path, name: &str) -> Result<PathBuf, XtaskError> {
    if !module_name_rule()?.is_match(name) {
        return Err(XtaskError::ModuleName {
            name: name.to_owned(),
        });
    }
    let folder = Path::new("crates/modules").join(name);
    if kind_at(root, &folder)?.is_some() {
        return Err(XtaskError::ModuleExists { path: folder });
    }
    Ok(folder)
}

/// Why the root manifest cannot take a module.
enum ManifestProblem {
    /// It is not TOML; the line where parsing stopped, when the parser says.
    Unparsable(Option<usize>),
    /// It is TOML without the shape of a workspace manifest, or it lists the module already.
    Shape(String),
}

impl ManifestProblem {
    /// The error that names the manifest at `path` with this problem.
    fn of_manifest(self, path: &Path) -> XtaskError {
        let path = path.to_path_buf();
        match self {
            Self::Unparsable(line) => XtaskError::Toml { path, line },
            Self::Shape(problem) => XtaskError::Manifest { path, problem },
        }
    }
}

/// `manifest` with the folder of the module `name` in `members` and `default-members`, before
/// the first adapter or at the end.
fn with_module(manifest: &str, name: &str) -> Result<String, ManifestProblem> {
    let mut document: DocumentMut = manifest.parse().map_err(|error: toml_edit::TomlError| {
        ManifestProblem::Unparsable(error.span().map(|span| line_at(manifest, span.start)))
    })?;
    let folder = format!("crates/modules/{name}");
    let workspace = table(document.as_table_mut(), "workspace", "workspace")?;
    for key in ["members", "default-members"] {
        let members = workspace
            .get_mut(key)
            .and_then(Item::as_array_mut)
            .ok_or_else(|| shape(format!("has no `workspace.{key}` array")))?;
        list_member(members, &folder)
            .ok_or_else(|| shape(format!("`workspace.{key}` lists {folder} already")))?;
    }
    Ok(document.to_string())
}

fn shape(problem: String) -> ManifestProblem {
    ManifestProblem::Shape(problem)
}

/// The table at `key` of `parent`, which the manifest names `shown`.
fn table<'a>(
    parent: &'a mut Table,
    key: &str,
    shown: &str,
) -> Result<&'a mut Table, ManifestProblem> {
    parent
        .get_mut(key)
        .and_then(Item::as_table_mut)
        .ok_or_else(|| shape(format!("has no `[{shown}]` table")))
}

/// Lists `folder` before the first adapter, where the modules go in the layers' order, or at
/// the end; `None` when the array lists it already.
fn list_member(members: &mut Array, folder: &str) -> Option<()> {
    if members.iter().any(|member| member.as_str() == Some(folder)) {
        return None;
    }
    let entry = Value::from(folder).decorated(NEW_LINE, "");
    let first_adapter = members.iter().position(|member| {
        member
            .as_str()
            .is_some_and(|path| path.starts_with("crates/adapters/"))
    });
    match first_adapter {
        Some(index) => members.insert_formatted(index, entry),
        None => members.push_formatted(entry),
    }
    Some(())
}

/// `template` with the module's name in its three forms.
fn filled(template: &str, name: &str) -> String {
    let pascal: String = name
        .split('_')
        .map(|word| {
            let mut letters = word.chars();
            letters
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + letters.as_str())
                .unwrap_or_default()
        })
        .collect();
    template
        .replace("{{module}}", name)
        .replace("{{Module}}", &pascal)
        .replace("{{MODULE}}", &name.to_ascii_uppercase())
}

/// Writes a file that must not exist yet, its folders made first.
fn write_new(path: &Path, text: &str) -> Result<(), XtaskError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(XtaskError::io(parent))?;
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(XtaskError::io(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_takes_the_name_in_its_three_forms() {
        assert_eq!(
            filled("{{module}} {{Module}} {{MODULE}}", "sign_in2"),
            "sign_in2 SignIn2 SIGN_IN2"
        );
        assert_eq!(filled("{{Module}}Error", "goals"), "GoalsError");
    }
}
