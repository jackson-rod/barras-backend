#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use support::Repo;

#[test]
fn a_range_of_good_commits_passes() {
    let repo = Repo::new();
    repo.commit("feat(BAR-1): add the first feature");
    repo.commit("docs(BAR-1): describe the first feature");

    let (code, stderr) = repo.xtask(&["check-commits", "HEAD~2..HEAD"]);

    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn a_bad_commit_fails_named_by_its_short_hash() {
    let repo = Repo::new();
    let bad = repo.commit("add the first feature");
    repo.commit("docs(BAR-1): describe the first feature");

    let (code, stderr) = repo.xtask(&["check-commits", "HEAD~2..HEAD"]);

    assert_eq!(code, Some(1), "{stderr}");
    let short = bad.get(..7).unwrap();
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(
        stderr.starts_with(&format!("{short}: commit subject rule")),
        "{stderr}"
    );
}

#[test]
fn a_range_that_is_a_git_option_is_refused_and_writes_nothing() {
    let repo = Repo::new();
    let target = repo.outside("written-by-git.txt");

    let (code, stderr) = repo.xtask(&["check-commits", &format!("--output={}", target.display())]);

    assert_eq!(code, Some(1), "{stderr}");
    assert!(!target.exists(), "git wrote {}", target.display());
}
