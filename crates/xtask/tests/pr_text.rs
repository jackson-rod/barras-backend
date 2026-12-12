#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::fs;
use std::process::Command;

use xtask::arch::workspace_root;

/// Runs `xtask check-pr` on a file that holds `text`, as CI writes the title and description.
fn check_pr(text: &str) -> (Option<i32>, String) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pull-request.txt");
    fs::write(&file, text).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("check-pr")
        .arg(&file)
        .output()
        .unwrap();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The lines of `text` that start with `prefix`, in order.
fn lines_starting_with<'a>(text: &'a str, prefix: &str) -> Vec<&'a str> {
    text.lines()
        .filter(|line| line.starts_with(prefix))
        .collect()
}

#[test]
fn a_good_title_and_a_markdown_description_pass() {
    let (code, stderr) = check_pr(
        "build(BAR-2): add the workspace skeleton\n\n## Ticket\n\nBAR-2:\n\n## What and why\n\nThe workspace and its checks.\n",
    );
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn a_title_that_breaks_the_subject_rule_fails() {
    let (code, stderr) = check_pr("Build/bar 2 workspace skeleton\n\n## Ticket\n\nBAR-2:\n");
    assert_eq!(code, Some(1), "{stderr}");
}

#[test]
fn a_title_never_passes_as_a_merge_or_revert_subject() {
    // A squash merge makes the title a commit git did not write, so the exemption for the
    // subjects git and GitHub write does not apply to it.
    for title in [
        "Merge branch 'x' into develop",
        "Revert \"feat(BAR-1): add x\"",
    ] {
        let (code, stderr) = check_pr(&format!("{title}\n\n## Ticket\n\nBAR-1:\n"));
        assert_eq!(code, Some(1), "{title}");
        assert!(stderr.contains("commit subject rule"), "{stderr}");
    }
}

#[test]
fn a_marker_that_skips_ci_fails_in_the_title_or_the_description() {
    for text in [
        "build(BAR-2): add the workspace skeleton [skip ci]\n\n## Ticket\n\nBAR-2:\n",
        "build(BAR-2): add the workspace skeleton\n\n## Notes\n\nDocs only, so [CI SKIP].\n",
        "build(BAR-2): add the workspace skeleton\n\n## Notes\n\nDocs only.\n\n\nskip-checks: true\n",
    ] {
        let (code, stderr) = check_pr(text);
        assert_eq!(code, Some(1), "{text}");
        assert!(stderr.contains("skip-CI marker rule"), "{stderr}");
    }
}

#[test]
fn attribution_under_a_markdown_heading_fails() {
    let (code, stderr) = check_pr(
        "build(BAR-2): add the workspace skeleton\n\n## Notes\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)\n",
    );
    assert_eq!(code, Some(1), "{stderr}");
}

#[test]
fn the_pull_request_template_passes_check_pr_and_carries_the_definition_of_done() {
    let template =
        fs::read_to_string(workspace_root().join(".github/pull_request_template.md")).unwrap();
    let title = "chore(BAR-93): give the pull request template the sections of the pr skill";
    let (code, stderr) = check_pr(&format!("{title}\n\n{template}"));
    assert_eq!(code, Some(0), "{stderr}");
    // GitHub stores a description with CRLF line ends, and CI writes it into the file as stored.
    let stored_by_github = template.replace('\n', "\r\n");
    let (code, stderr) = check_pr(&format!("{title}\n\n{stored_by_github}"));
    assert_eq!(code, Some(0), "with CRLF line ends: {stderr}");

    assert_eq!(
        lines_starting_with(&template, "## "),
        [
            "## Ticket",
            "## Summary",
            "## Evidence",
            "## Merge Danger",
            "## Definition of done",
        ]
    );

    // The four items of ADR-0017, under Definition of done and nowhere else. Each starts
    // unticked: the author ticks it once the change meets it.
    let items = [
        "Tests per layer",
        "OpenAPI metadata",
        "Docs",
        "`just verify` is green",
    ];
    let every_box = lines_starting_with(&template, "- [");
    assert_eq!(every_box.len(), items.len(), "{every_box:#?}");
    let (_, done) = template.split_once("\n## Definition of done\n").unwrap();
    let boxes = lines_starting_with(done, "- [");
    assert_eq!(
        boxes.len(),
        items.len(),
        "a box sits outside Definition of done: {every_box:#?}"
    );
    for (line, item) in boxes.iter().zip(items) {
        assert!(
            line.starts_with(&format!("- [ ] {item}")),
            "expected an unticked box that begins with {item:?}, got {line:?}"
        );
    }
}
