#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::fs;
use std::path::{Path, PathBuf};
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
    /// A repository with one commit on `main`, so that a range has a commit to start from.
    fn new() -> Repo {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("gitconfig"), "").unwrap();
        fs::create_dir(root.path().join("repo")).unwrap();
        let repo = Repo { root };
        repo.git(&["init", "--quiet", "--initial-branch=main"]);
        repo.commit("chore(BAR-1): start the repository");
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

    /// Runs git and returns its standard output; a failure fails the test.
    fn git(&self, args: &[&str]) -> String {
        let output = self.command(Path::new("git")).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// Commits nothing under `message`, and returns the commit's hash.
    fn commit(&self, message: &str) -> String {
        self.git(&[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "--allow-empty",
            "--message",
            message,
        ]);
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }

    /// Runs `xtask check-commits <range>` in the repository.
    fn check_commits(&self, range: &str) -> (Option<i32>, String) {
        let output = self
            .command(Path::new(env!("CARGO_BIN_EXE_xtask")))
            .args(["check-commits", range])
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    /// A path in the temporary folder, outside the repository.
    fn outside(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }
}

#[test]
fn a_range_of_good_commits_passes() {
    let repo = Repo::new();
    repo.commit("feat(BAR-1): add the first feature");
    repo.commit("docs(BAR-1): describe the first feature");

    let (code, stderr) = repo.check_commits("HEAD~2..HEAD");

    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn a_bad_commit_fails_named_by_its_short_hash() {
    let repo = Repo::new();
    let bad = repo.commit("add the first feature");
    repo.commit("docs(BAR-1): describe the first feature");

    let (code, stderr) = repo.check_commits("HEAD~2..HEAD");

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

    let (code, stderr) = repo.check_commits(&format!("--output={}", target.display()));

    assert_eq!(code, Some(1), "{stderr}");
    assert!(!target.exists(), "git wrote {}", target.display());
}
