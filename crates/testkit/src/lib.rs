//! Test-only helpers for the workspace's tests; only dev-dependencies take this crate
//! (`testkit-dev-only`). It holds:
//!
//! - containers, for the `int_` and `e2e_` tests, each removed when the test ends:
//!   [`PostgresContainer`], a throwaway Postgres 18 that one test starts and reads with `psql`
//!   inside it; [`LoopbackRelay`], a port of this machine that leads to one, or to two in turn, as
//!   a relay to another machine would; and [`ValkeyContainer`], a throwaway Valkey 9 without
//!   persistence that one test starts, reads with `valkey-cli` inside it, can stop and start
//!   again on the same port, and can freeze. Each comes from the image of its service in
//!   `compose.yaml`;
//! - fixtures: the files of the repository ([`repository_file`]), the variables of an env file
//!   such as `.env.example` ([`env_file`]), a folder of seed files that a test writes
//!   ([`SeedFolder`]) and a port of this machine where nothing listens ([`closed_port`]);
//! - the process helper ([`process`]): a workspace binary started with a clean environment,
//!   stopped with SIGTERM, and what it printed.
//!
//! It reads no environment variable, apart from the coverage profile the process helper hands
//! on, so a test reaches only the containers it started, never the local database or the local
//! Valkey.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test support: a step that fails must stop the test that took it

mod closed_port;
mod compose;
mod container;
mod env_file;
mod postgres;
// The binaries stop on SIGTERM, a Unix signal, and Barras builds and runs only on Unix.
#[cfg(unix)]
pub mod process;
mod repository_file;
mod seed_folder;
mod valkey;

pub use closed_port::closed_port;
pub use env_file::env_file;
pub use postgres::{LoopbackRelay, PostgresContainer};
pub use repository_file::repository_file;
pub use seed_folder::SeedFolder;
pub use valkey::ValkeyContainer;
