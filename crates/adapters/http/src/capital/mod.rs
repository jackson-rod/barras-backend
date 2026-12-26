//! The routes of capital (BAR-22 spec §3.14): a person's accounts, listed, opened, changed and
//! archived; their investments, the same; the movements of each, recorded, deleted and listed;
//! the categories they made, and their income and expenses (BAR-43 spec §3.14); the money they
//! move between their accounts (BAR-114 plan); what was read and waits for them to confirm it
//! (BAR-49 plan); and what they asked to repeat every month (BAR-115 plan).

mod draft_routes;
mod dto;
mod made;
mod repetition_routes;
mod routes;
mod transaction_routes;
mod transfer_routes;

pub use draft_routes::DraftUseCases;
pub use repetition_routes::RepetitionUseCases;
use routes::Shared;
pub use routes::{CapitalUseCases, capital_routes};
pub use transaction_routes::TransactionUseCases;
pub use transfer_routes::TransferUseCases;
