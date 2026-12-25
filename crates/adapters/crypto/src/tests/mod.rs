//! The tests that need this crate's `testing` feature, which a test under `tests/` would get only
//! through a dependency of the crate on itself (ADR-0027).

mod access_tokens;
mod drafts;
mod id_tokens;
mod keys;
mod passkeys;
mod retention;
mod secrets;

use std::fmt::Write as _;

/// A digest's 32 bytes in lower-case hex, as OpenSSL prints them.
fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}
