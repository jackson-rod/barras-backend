//! A git repository in a temporary folder, for the tests that run xtask's git checks.

#![allow(dead_code)] // each test crate that declares this module uses a part of it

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
pub struct Repo {
    root: TempDir,
}

impl Repo {
    /// A repository with one commit on `main`: a range needs a commit to start from, and on
    /// an unborn branch git cannot name `HEAD`'s branch.
    pub fn new() -> Repo {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("gitconfig"), "").unwrap();
        fs::create_dir(root.path().join("repo")).unwrap();
        let repo = Repo { root };
        repo.git(&["init", "--quiet", "--initial-branch=main"]);
        repo.commit("chore(BAR-1): start the repository");
        repo
    }

    /// Runs git and returns its standard output; a failure fails the test.
    pub fn git(&self, args: &[&str]) -> String {
        let output = self.command(Path::new("git")).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// Commits nothing under `message`, and returns the commit's hash.
    pub fn commit(&self, message: &str) -> String {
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

    /// Runs xtask with `args` in the repository: its exit code and its standard error.
    pub fn xtask(&self, args: &[&str]) -> (Option<i32>, String) {
        let output = self
            .command(Path::new(env!("CARGO_BIN_EXE_xtask")))
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    /// A path in the temporary folder, outside the repository.
    pub fn outside(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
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
}
