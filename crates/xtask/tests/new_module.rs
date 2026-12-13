#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use xtask::arch::{Violation, check_workspace};
use xtask::error::XtaskError;
use xtask::new_module::new_module;
use xtask::structure::check_structure;

/// A root manifest laid out as the real one is: arrays one group to a line, a comment above
/// a key, and the dependencies in name order.
const MANIFEST: &str = r#"[workspace]
resolver = "3"
members = [
  "crates/kernel",
  "crates/adapters/postgres", "crates/workspace-hack",
]
# What a plain cargo build builds.
default-members = [
  "crates/kernel",
  "crates/adapters/postgres", "crates/workspace-hack",
]

[workspace.package]
version = "0.1.0"
edition = "2024"
rust-version = "1.100"
publish = false

[workspace.dependencies]
# The async ports, used behind `dyn`.
async-trait = "0.1.92"
barras-adapter-postgres = { path = "crates/adapters/postgres" }
barras-kernel = { path = "crates/kernel" }
thiserror = "2.0.21"
tokio = "1.54.1"
workspace-hack = { version = "0.1", path = "crates/workspace-hack" }

[workspace.lints.rust]
unsafe_code = "forbid"
"#;

/// `MANIFEST` once `sign_in` is generated: two lines more, and every other byte the same. No
/// dependency names the module yet, so `[workspace.dependencies]` does not declare it: cargo warns
/// on a workspace dependency no member takes, which fails `just lint`.
const MANIFEST_WITH_SIGN_IN: &str = r#"[workspace]
resolver = "3"
members = [
  "crates/kernel",
  "crates/modules/sign_in",
  "crates/adapters/postgres", "crates/workspace-hack",
]
# What a plain cargo build builds.
default-members = [
  "crates/kernel",
  "crates/modules/sign_in",
  "crates/adapters/postgres", "crates/workspace-hack",
]

[workspace.package]
version = "0.1.0"
edition = "2024"
rust-version = "1.100"
publish = false

[workspace.dependencies]
# The async ports, used behind `dyn`.
async-trait = "0.1.92"
barras-adapter-postgres = { path = "crates/adapters/postgres" }
barras-kernel = { path = "crates/kernel" }
thiserror = "2.0.21"
tokio = "1.54.1"
workspace-hack = { version = "0.1", path = "crates/workspace-hack" }

[workspace.lints.rust]
unsafe_code = "forbid"
"#;

fn write(root: &Path, relative: &str, content: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn stub_package(root: &Path, dir: &str, name: &str) {
    write(
        root,
        &format!("{dir}/Cargo.toml"),
        &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
    );
    write(root, &format!("{dir}/src/lib.rs"), "");
}

/// A workspace that both checks read: `MANIFEST`, its three members and an ADR index.
fn workspace() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "Cargo.toml", MANIFEST);
    write(
        root.path(),
        "docs/adr/README.md",
        "# Architecture decisions\n",
    );
    stub_package(root.path(), "crates/kernel", "barras-kernel");
    stub_package(
        root.path(),
        "crates/adapters/postgres",
        "barras-adapter-postgres",
    );
    stub_package(root.path(), "crates/workspace-hack", "workspace-hack");
    root
}

fn manifest(root: &Path) -> String {
    fs::read_to_string(root.join("Cargo.toml")).unwrap()
}

#[test]
fn a_generated_module_passes_the_structure_and_architecture_checks() {
    let root = workspace();
    new_module(root.path(), "sign_in").unwrap();
    assert_eq!(check_structure(root.path()).unwrap(), Vec::<String>::new());
    assert_eq!(
        check_workspace(root.path()).unwrap(),
        Vec::<Violation>::new()
    );
}

#[test]
fn the_root_manifest_gains_the_module_and_keeps_every_other_byte() {
    let root = workspace();
    new_module(root.path(), "sign_in").unwrap();
    assert_eq!(manifest(root.path()), MANIFEST_WITH_SIGN_IN);
}

#[test]
fn a_module_goes_at_the_end_of_lists_that_hold_no_adapter() {
    let root = workspace();
    let without_adapters = MANIFEST.replace("\"crates/adapters/postgres\", ", "");
    write(root.path(), "Cargo.toml", &without_adapters);
    new_module(root.path(), "goals").unwrap();
    let members = "members = [\n  \"crates/kernel\",\n  \"crates/workspace-hack\",\n  \"crates/modules/goals\",\n]";
    assert!(
        manifest(root.path()).contains(members),
        "{}",
        manifest(root.path())
    );
}

#[test]
fn the_generated_files_name_the_module_and_keep_no_placeholder() {
    let root = workspace();
    let written = new_module(root.path(), "sign_in").unwrap();
    let module = Path::new("crates/modules/sign_in");
    for file in [
        "README.md",
        "Cargo.toml",
        "src/lib.rs",
        "src/domain/mod.rs",
        "src/domain/errors.rs",
        "src/ports/mod.rs",
        "src/ports/example_source.rs",
        "src/application/mod.rs",
        "src/application/get_example.rs",
    ] {
        assert!(written.contains(&module.join(file)), "{file}");
    }
    assert_eq!(written.last().unwrap(), Path::new("Cargo.toml"));
    assert_eq!(written.len(), 10, "{written:?}");
    for file in &written {
        let text = fs::read_to_string(root.path().join(file)).unwrap();
        assert!(!text.contains("{{"), "{}", file.display());
    }
    let errors = fs::read_to_string(root.path().join(module.join("src/domain/errors.rs"))).unwrap();
    assert!(errors.contains("pub enum SignInError"));
    assert!(errors.contains("\"SIGN_IN_UNAVAILABLE\""));
    let cargo = fs::read_to_string(root.path().join(module.join("Cargo.toml"))).unwrap();
    assert!(cargo.contains("name = \"barras-sign_in\""));
}

#[test]
fn a_second_run_is_refused_and_changes_nothing() {
    let root = workspace();
    new_module(root.path(), "sign_in").unwrap();
    let readme = root.path().join("crates/modules/sign_in/README.md");
    fs::write(&readme, "edited\n").unwrap();
    let error = new_module(root.path(), "sign_in").unwrap_err();
    assert!(matches!(error, XtaskError::ModuleExists { .. }), "{error}");
    assert_eq!(manifest(root.path()), MANIFEST_WITH_SIGN_IN);
    assert_eq!(fs::read_to_string(readme).unwrap(), "edited\n");
}

#[test]
fn a_name_that_is_not_snake_case_is_refused_before_any_file_exists() {
    let root = workspace();
    for name in [
        "", "Identity", "sign-in", "_sign", "sign__in", "sign_", "1st", "../x", "a/b",
    ] {
        let error = new_module(root.path(), name).unwrap_err();
        assert!(
            matches!(error, XtaskError::ModuleName { .. }),
            "{name:?}: {error}"
        );
    }
    assert!(!root.path().join("crates/modules").exists());
    assert_eq!(manifest(root.path()), MANIFEST);
}

#[test]
fn a_root_without_a_workspace_manifest_is_refused_before_any_file_exists() {
    let root = workspace();
    fs::remove_file(root.path().join("Cargo.toml")).unwrap();
    assert!(matches!(
        new_module(root.path(), "goals").unwrap_err(),
        XtaskError::Io { .. }
    ));
    write(root.path(), "Cargo.toml", "[workspace\n");
    assert!(matches!(
        new_module(root.path(), "goals").unwrap_err(),
        XtaskError::Toml { .. }
    ));
    write(root.path(), "Cargo.toml", "[workspace]\nresolver = \"3\"\n");
    assert!(matches!(
        new_module(root.path(), "goals").unwrap_err(),
        XtaskError::Manifest { .. }
    ));
    assert!(!root.path().join("crates/modules").exists());
}

#[test]
fn the_real_manifest_gains_two_lines_and_keeps_the_others_in_order() {
    let real = fs::read_to_string(xtask::arch::workspace_root().join("Cargo.toml")).unwrap();
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "Cargo.toml", &real);
    new_module(root.path(), "sign_in").unwrap();
    let edited = manifest(root.path());
    let added = [
        "  \"crates/modules/sign_in\",",
        "  \"crates/modules/sign_in\",",
    ];
    let mut kept: Vec<&str> = edited.lines().collect();
    for line in added {
        let at = kept.iter().position(|kept| *kept == line).unwrap();
        kept.remove(at);
    }
    assert_eq!(kept, real.lines().collect::<Vec<_>>());
    assert_eq!(
        edited.len(),
        real.len() + added.iter().map(|line| line.len() + 1).sum::<usize>()
    );
}

#[test]
fn the_generated_sources_are_formatted() {
    let root = workspace();
    let written = new_module(root.path(), "sign_in").unwrap();
    let sources: Vec<PathBuf> = written
        .iter()
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .map(|path| root.path().join(path))
        .collect();
    assert_eq!(sources.len(), 7);
    let output = Command::new("rustfmt")
        .args(["--check", "--edition", "2024"])
        .args(&sources)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn a_manifest_that_lists_the_module_already_is_refused_before_any_file_exists() {
    let listed = MANIFEST.replacen(
        "  \"crates/kernel\",\n",
        "  \"crates/kernel\", \"crates/modules/goals\",\n",
        1,
    );
    let without_default_members = MANIFEST.replace("default-members = [", "default = [");
    for manifest_text in [listed, without_default_members] {
        let root = workspace();
        write(root.path(), "Cargo.toml", &manifest_text);
        let error = new_module(root.path(), "goals").unwrap_err();
        assert!(matches!(error, XtaskError::Manifest { .. }), "{error}");
        assert_eq!(manifest(root.path()), manifest_text);
        assert!(!root.path().join("crates/modules").exists());
    }
}

fn xtask(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn the_command_names_each_file_it_wrote() {
    let root = workspace();
    let output = xtask(&["new-module", "goals", root.path().to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 10, "{stdout}");
    assert!(stdout.contains(&format!(
        "wrote {}",
        PathBuf::from("crates/modules/goals/src/lib.rs").display()
    )));
    assert!(stdout.contains("wrote Cargo.toml"));
}

#[test]
fn the_command_refuses_a_bad_name_on_one_line_and_an_unknown_command_line() {
    let root = workspace();
    let output = xtask(&["new-module", "Goals", root.path().to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8(output.stderr).unwrap().lines().count(), 1);
    assert_eq!(xtask(&["new-module"]).status.code(), Some(2));
}
