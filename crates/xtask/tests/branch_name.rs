#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use support::Repo;

#[test]
fn a_good_name_passes() {
    let (code, stderr) = Repo::new().xtask(&["check-branch", "fix/BAR-92-harden-repo-checks"]);
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn a_bad_name_fails() {
    let (code, stderr) = Repo::new().xtask(&["check-branch", "Fix/bar-92_harden"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.starts_with("branch name rule: expected"), "{stderr}");
}

#[test]
fn head_fails_as_naming_no_branch() {
    let (code, stderr) = Repo::new().xtask(&["check-branch", "HEAD"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(
        stderr,
        "branch name rule: \"HEAD\" names no branch; give the branch's name, or no name to check the current branch\n"
    );
}

#[test]
fn with_no_name_a_detached_head_passes() {
    let repo = Repo::new();
    repo.git(&["checkout", "--quiet", "--detach"]);
    let (code, stderr) = repo.xtask(&["check-branch"]);
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn with_no_name_a_badly_named_current_branch_fails() {
    let repo = Repo::new();
    repo.git(&["checkout", "--quiet", "-b", "wip_harden"]);
    let (code, stderr) = repo.xtask(&["check-branch"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.starts_with("branch name rule: expected") && stderr.contains("\"wip_harden\""),
        "{stderr}"
    );
}
