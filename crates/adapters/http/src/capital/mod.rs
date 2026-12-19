//! The routes of accounts (BAR-22 spec §3.14): a person's accounts, listed, opened, changed and
//! archived.

mod dto;
mod routes;

pub use routes::{CapitalUseCases, capital_routes};
