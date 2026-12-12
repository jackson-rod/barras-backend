#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::process::Command;

/// The binary checks the workspace it was built in, which keeps every rule: so a run passes
/// in silence, as the hooks and CI expect of it.
#[test]
fn check_arch_passes_in_silence_on_the_real_workspace() {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("check-arch")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(stderr, "");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
}
