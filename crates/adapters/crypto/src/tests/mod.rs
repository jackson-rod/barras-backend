//! The tests that need this crate's `testing` feature, which a test under `tests/` would get only
//! through a dependency of the crate on itself (ADR-0027).

mod access_tokens;
mod id_tokens;
mod keys;
mod passkeys;
mod secrets;
