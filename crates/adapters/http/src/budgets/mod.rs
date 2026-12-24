//! The routes of budgets (BAR-43 spec §3.6, §3.14): a person's limits on what they spend, listed
//! with their progress, created, changed and deleted, and what the first ones may start from.

mod dto;
mod routes;

pub use routes::{BudgetsUseCases, budgets_routes};
