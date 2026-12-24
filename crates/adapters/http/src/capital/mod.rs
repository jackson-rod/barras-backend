//! The routes of capital (BAR-22 spec §3.14): a person's accounts, listed, opened, changed and
//! archived; their investments, the same; the movements of each, recorded, deleted and listed;
//! and the categories they made (BAR-43 spec §3.14).

mod dto;
mod routes;

pub use routes::{CapitalUseCases, capital_routes};
