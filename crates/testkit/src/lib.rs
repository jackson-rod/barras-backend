//! Test-only helpers for the workspace's tests; only dev-dependencies take this crate
//! (`testkit-dev-only`). It holds:
//!
//! - containers, for the `int_` and `e2e_` tests, each removed when the test ends:
//!   [`PostgresContainer`], a throwaway Postgres 18 that one test starts and reads with `psql`
//!   inside it, that serves TLS alone with a certificate of the test's own [`TestAuthority`], and
//!   that a test which counts waits reaches through a relay on its own thread
//!   ([`same_thread_url`](PostgresContainer::same_thread_url)); [`LoopbackRelay`], a port of this
//!   machine that leads to one, or to two in turn, as a relay to another machine would;
//!   [`ValkeyContainer`], a throwaway Valkey 9 without persistence that one test starts, reads
//!   with `valkey-cli` inside it, can stop and start again on the same port, and can freeze; and
//!   [`MailpitContainer`], a throwaway Mailpit that keeps every message sent to it over SMTP and
//!   shows them through its API, and can require STARTTLS. Each comes from the image of its
//!   service in `compose.yaml`;
//! - fixtures: the files of the repository ([`repository_file`]), the variables of an env file
//!   such as `.env.example` ([`env_file`]), a folder of seed files that a test writes
//!   ([`SeedFolder`]) and a port of this machine where nothing listens ([`closed_port`]),
//!   or one that a stopped container keeps ([`restart_port`]);
//! - a future dropped at one of its waits ([`dropped_at_wait`]), as a request's is when its app
//!   closes the connection;
//! - the process helper ([`process`]): a workspace binary started with a clean environment,
//!   stopped with SIGTERM, and what it printed;
//! - a websocket client ([`WebSocketClient`]) for the realtime gateway's tests and the load
//!   smoke: one `ws://` connection with a read buffer of 4 KiB, which sends JSON, raw and
//!   oversize frames, and reads the server's frames and its close, each within a deadline;
//! - a recorded source ([`RecordedSource`]) for the providers' contract tests: a server on a port
//!   of `127.0.0.1` that answers the exchanges of a recording, each once, and fails the test on a
//!   request it holds no exchange for, or on an exchange no request asked for;
//! - a recorded stream ([`RecordedStream`]) for those of a source's websocket: a server on a port of
//!   `127.0.0.1`, over TLS 1.2 alone when a test asks, that plays the frames of a recording, one
//!   connection after another, and fails the test on a frame of the client it does not expect.
//!
//! It reads no environment variable, apart from the coverage profile the process helper hands
//! on, so a test reaches only the containers it started, never the local database, the local
//! Valkey or the local Mailpit.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test support: a step that fails must stop the test that took it

mod authority;
mod closed_port;
mod compose;
mod container;
mod dropped_at_wait;
mod env_file;
mod mailpit;
mod postgres;
// The binaries stop on SIGTERM, a Unix signal, and Barras builds and runs only on Unix.
#[cfg(unix)]
pub mod process;
mod recorded_source;
mod recorded_stream;
mod repository_file;
mod restart_port;
mod same_thread_relay;
mod seed_folder;
mod valkey;
mod websocket;

pub use authority::{ServerCertificate, TestAuthority};
pub use closed_port::closed_port;
pub use dropped_at_wait::dropped_at_wait;
pub use env_file::env_file;
pub use mailpit::MailpitContainer;
pub use postgres::{LoopbackRelay, PostgresContainer};
pub use recorded_source::RecordedSource;
pub use recorded_stream::RecordedStream;
pub use repository_file::repository_file;
pub use restart_port::restart_port;
pub use seed_folder::SeedFolder;
pub use valkey::ValkeyContainer;
pub use websocket::{Close, ConnectError, Received, Refusal, WebSocketClient};
