//! The routes of capital (BAR-22 spec §3.14): a person's accounts, listed, opened, changed and
//! archived; their investments, the same; and the movements of each, recorded, deleted and
//! listed.

mod dto;
mod routes;

pub use routes::{CapitalUseCases, capital_routes};
