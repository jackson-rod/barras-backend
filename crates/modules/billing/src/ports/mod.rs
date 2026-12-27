//! The module's ports: a trait for each role an outside system plays for it.

mod customer_ids;
mod customer_remover;
mod notice_signatures;
mod notice_store;
mod plan_events;
mod removal_store;
mod subscription_source;
mod subscription_store;
mod sync_limit;

pub use customer_ids::CustomerIds;
pub use customer_remover::{CustomerRemover, Removal};
pub use notice_signatures::NoticeSignatures;
pub use notice_store::NoticeStore;
pub use plan_events::PlanEvents;
pub use removal_store::RemovalStore;
pub use subscription_source::SubscriptionSource;
pub use subscription_store::{DueCursor, DueCustomer, Kept, SubscriptionStore};
pub use sync_limit::SyncLimit;
