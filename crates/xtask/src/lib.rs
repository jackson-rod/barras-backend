//! Repository tooling. A library so integration tests can reach the checks; `main.rs` only dispatches.

pub mod arch;
pub mod coverage;
pub mod error;
pub mod git_rules;
pub mod layout;
pub mod new_module;
pub mod regular_file;
pub mod structure;
pub mod walk;
