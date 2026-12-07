//! The gateway's tests that need more than one module: fakes of its ports, a fake socket on
//! tokio's paused clock for the session's deadlines, and the route served on a real socket, as
//! a client meets it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // tests: a step that fails must fail the test

mod fake_socket;
mod fakes;
mod served;
mod session_handshake;
mod session_honesty;
mod session_market;
mod session_shutdown;
mod session_user_events;
mod socket_flood;
mod socket_handshake;
mod socket_honesty;
mod socket_market;
mod socket_shutdown;
mod socket_user_events;
