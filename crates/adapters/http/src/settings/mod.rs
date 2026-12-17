//! The onboarding and settings routes (BAR-96 spec §3.13): the onboarding's seven steps and its
//! completion, the settings and their writes, and the catalogs both offer.

mod dto;
mod routes;

pub use routes::{SettingsUseCases, settings_routes};
