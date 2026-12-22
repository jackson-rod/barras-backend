//! A git repository in a temporary folder, for the tests that run xtask's git checks.

#![allow(dead_code)] // each test crate that declares this module uses a part of it

use std::fs;
use std::os::unix::fs::PermissionsExt;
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

    /// A path in the repository.
    pub fn path(&self, name: &str) -> PathBuf {
        self.root.path().join("repo").join(name)
    }

    /// Copies a file of this workspace to the same place in the repository, its mode included.
    pub fn copy_from_workspace(&self, file: &str) {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let copy = self.path(file);
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        fs::copy(workspace.join(file), copy).unwrap();
    }

    /// Puts a bash script of this body before every other `name` on the `PATH` of `script`.
    pub fn stand_in(&self, name: &str, body: &str) {
        let folder = self.outside("bin");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(name);
        fs::write(&file, format!("#!/usr/bin/env bash\n{body}\n")).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Runs a script of the repository with `args`: its exit code and its standard error.
    pub fn script(&self, script: &str, args: &[&str]) -> (Option<i32>, String) {
        let (code, _, errors) = self.script_with(script, args, &[]);
        (code, errors)
    }

    /// The same, with these variables too: its exit code, its standard output and its standard error.
    pub fn script_with(
        &self,
        script: &str,
        args: &[&str],
        variables: &[(&str, &Path)],
    ) -> (Option<i32>, String, String) {
        let mut path = self.outside("bin").into_os_string();
        path.push(":");
        // The one cargo ran with: the repository reads no variable at run time (ADR-0016).
        path.push(env!("PATH"));
        let output = self
            .command(&self.path(script))
            .args(args)
            .envs(variables.iter().copied())
            .env("PATH", path)
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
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
