//! The routes of goals (BAR-50 spec §3.9): what a person saves for, what is set aside for each and
//! in which of their accounts and investments it is.

mod dto;
mod routes;

pub use routes::{GoalsUseCases, goals_routes};
