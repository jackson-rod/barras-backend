//! The tests of the whole app: requests sent in-process through `TestClient`, or over a socket
//! with `fetch`, to a fixture app built with `ApiRouter`, as the real app is.
//!
//! They live inside the crate rather than under `tests/` because they need the `testing`
//! module. An integration test would get it only through a dev dependency of this crate on
//! itself, which `check-arch` refuses as an adapter depending on an adapter.

mod association;
mod billing;
mod budgets;
mod capital;
mod code_guard;
mod field_guard;
mod goals;
mod health;
mod http_metrics;
mod identity;
mod indicators;
mod markets;
mod news;
mod path_ids;
mod realtime;
mod request_log;
mod route_guard;
mod server;
mod settings;
mod signed_in;
mod stack;
mod support;
mod timeout;
mod tracker;
mod upgrade;
mod validation;
