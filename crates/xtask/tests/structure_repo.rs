#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::fs;
use std::path::Path;

use xtask::arch::workspace_root;
use xtask::structure::check_structure;

fn write(root: &Path, path: &str, text: &str) {
    let full = root.join(path);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, text).unwrap();
}

#[test]
fn a_nested_file_a_folder_in_docs_adr_and_a_missing_successor_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "docs/adr/README.md", "[0001](0001-a.md)\n");
    write(
        root,
        "docs/adr/0001-a.md",
        "# ADR-0001: A\n\nStatus: Superseded by ADR-0002\n",
    );
    write(
        root,
        "docs/adr/drafts/0002-b.md",
        "# ADR-0002: B\n\nStatus: Accepted\n",
    );
    let tested = "#[cfg(test)]\nmod tests {}\n";
    let module = "crates/modules/capital";
    write(root, &format!("{module}/README.md"), "");
    write(root, &format!("{module}/src/lib.rs"), "");
    write(root, &format!("{module}/src/domain/errors.rs"), "");
    write(root, &format!("{module}/src/ports/mod.rs"), "");
    write(
        root,
        &format!("{module}/src/application/add_account.rs"),
        tested,
    );
    write(
        root,
        &format!("{module}/src/application/services/pricing.rs"),
        "fn f() {}\n",
    );
    assert_eq!(
        check_structure(root).unwrap(),
        [
            "\"docs/adr/drafts\": must be a regular file, not a folder",
            "0001-a.md: status line names ADR-0002, which does not exist",
            "capital: src/application/services/pricing.rs has no tests",
        ]
    );
}

#[test]
fn the_real_repository_is_clean_from_any_directory() {
    // workspace_root() does not depend on the current directory
    std::env::set_current_dir(workspace_root().join("crates/kernel")).unwrap();
    assert_eq!(
        check_structure(&workspace_root()).unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn the_command_works_from_a_subdirectory() {
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("check-structure")
        .current_dir(workspace_root().join("crates/kernel"))
        .status()
        .unwrap();
    assert!(status.success());
}
