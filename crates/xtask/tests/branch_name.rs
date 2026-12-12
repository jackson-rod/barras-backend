#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

/// The variables that point git at another repository or configuration. A `pre-push` hook
/// sets some of them, and the tests run under it, so with any of them left the commands of
/// a test could reach this repository.
const GIT_LOCATION_VARIABLES: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
];

/// A repository in a temporary folder, beside an empty global configuration. Every command,
/// git's and xtask's, runs in it with the same environment, since the git that xtask runs
/// inherits xtask's.
struct Repo {
    root: TempDir,
}

impl Repo {
    /// A repository with one commit on `main`: on an unborn branch git cannot name `HEAD`'s
    /// branch, and `check-branch` would fail on that rather than on the rule.
    fn new() -> Repo {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("gitconfig"), "").unwrap();
        fs::create_dir(root.path().join("repo")).unwrap();
        let repo = Repo { root };
        repo.git(&["init", "--quiet", "--initial-branch=main"]);
        repo.git(&[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "--allow-empty",
            "--message",
            "chore(BAR-1): start the repository",
        ]);
        repo
    }

    fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command.current_dir(self.root.path().join("repo"));
        for variable in GIT_LOCATION_VARIABLES {
            command.env_remove(variable);
        }
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.root.path().join("gitconfig"))
            .env("HOME", self.root.path())
            .env("GIT_AUTHOR_NAME", "Ana Gomez")
            .env("GIT_AUTHOR_EMAIL", "ana@example.com")
            .env("GIT_COMMITTER_NAME", "Ana Gomez")
            .env("GIT_COMMITTER_EMAIL", "ana@example.com");
        command
    }

    /// Runs git; a failure fails the test.
    fn git(&self, args: &[&str]) {
        let output = self.command(Path::new("git")).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Runs `xtask check-branch` with `args` in the repository.
    fn check_branch(&self, args: &[&str]) -> (Option<i32>, String) {
        let output = self
            .command(Path::new(env!("CARGO_BIN_EXE_xtask")))
            .arg("check-branch")
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }
}

#[test]
fn a_good_name_passes() {
    let (code, stderr) = Repo::new().check_branch(&["fix/BAR-92-harden-repo-checks"]);
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn a_bad_name_fails() {
    let (code, stderr) = Repo::new().check_branch(&["Fix/bar-92_harden"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.starts_with("branch name rule: expected"), "{stderr}");
}

#[test]
fn head_fails_as_naming_no_branch() {
    let (code, stderr) = Repo::new().check_branch(&["HEAD"]);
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
    let (code, stderr) = repo.check_branch(&[]);
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn with_no_name_a_badly_named_current_branch_fails() {
    let repo = Repo::new();
    repo.git(&["checkout", "--quiet", "-b", "wip_harden"]);
    let (code, stderr) = repo.check_branch(&[]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.starts_with("branch name rule: expected") && stderr.contains("\"wip_harden\""),
        "{stderr}"
    );
}
