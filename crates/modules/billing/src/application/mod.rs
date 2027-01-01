//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod get_customer;
mod get_plan;
mod get_plans;
mod get_subscription;
mod handle_notice;
mod prune_notices;
mod remove_customers;
mod renew_subscriptions;
mod services;
mod sync_subscription;

pub use get_customer::GetCustomer;
pub use get_plan::GetPlan;
pub use get_plans::GetPlans;
pub use get_subscription::GetSubscription;
pub use handle_notice::{HandleNotice, HandleNoticeInput, ReadNotice};
pub use prune_notices::PruneNotices;
pub use remove_customers::{RemovalReport, RemoveCustomers, RemoveCustomersInput};
pub use renew_subscriptions::{RenewSubscriptions, RenewSubscriptionsInput, RenewalReport};
pub use services::customer_reader::CustomerReader;
pub use sync_subscription::SyncSubscription;
