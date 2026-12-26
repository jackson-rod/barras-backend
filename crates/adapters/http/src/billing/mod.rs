//! The routes of billing (BAR-53 spec §3.17): a person's subscription, the id by which RevenueCat
//! knows them, and a reading after a purchase; and the webhook by which RevenueCat says that
//! something changed, which is no route of the app and enters by a door of its own.

mod dto;
mod routes;
mod webhook;

pub use routes::{BillingUseCases, billing_routes};
pub use webhook::SubscriptionNotices;
