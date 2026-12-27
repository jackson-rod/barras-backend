//! The `data` of the routes of billing.

use barras_billing::domain::customer::CustomerId;
use barras_billing::domain::subscription::Store;
use barras_billing::domain::summary::{Standing, SubscriptionSummary};
use serde::Serialize;
use utoipa::ToSchema;

use crate::identity::Plan;
use crate::timestamp::Timestamp;

/// The plan of the signed-in user, and the subscription it comes from.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct Subscription {
    #[schema(inline)]
    plan: Plan,
    /// When the plan ends, as `GET /me` says it: up to 24 hours after `endsAt` for a subscription
    /// that renews; `null` while it does not end.
    #[schema(value_type = Option<String>, format = DateTime)]
    plan_expires_at: Option<Timestamp>,
    #[schema(inline)]
    state: SubscriptionState,
    /// When the store renews or ends it, by `state`; `null` without a subscription, or for one
    /// paused with no date to go on or without an end.
    #[schema(value_type = Option<String>, format = DateTime)]
    ends_at: Option<Timestamp>,
    #[schema(inline)]
    store: Option<SubscriptionStore>,
    /// Where the store lets the user change, pay or cancel it; `null` when it gives no link.
    #[schema(format = "uri", max_length = 2048)]
    management_url: Option<String>,
}

/// How the subscription stands: `ending` gives Pro until `endsAt` and does not renew;
/// `payment_problem` is one the store could not charge.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum SubscriptionState {
    None,
    Trial,
    Active,
    Ending,
    PaymentProblem,
}

/// Where it was bought: `promotional` is a gift of Barras, and `unknown` a store the app does not
/// sell in.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum SubscriptionStore {
    AppStore,
    PlayStore,
    Promotional,
    Unknown,
}

/// The id with which the app sets up RevenueCat.
// No `Debug`: whoever holds the id can take the person's purchases.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct SubscriptionCustomer {
    /// A random UUID version 4, the same on every call. Keep it as a secret: never log it.
    #[schema(format = "uuid")]
    customer_id: String,
}

impl From<SubscriptionSummary> for Subscription {
    fn from(summary: SubscriptionSummary) -> Self {
        Self {
            plan: summary.plan.plan().into(),
            plan_expires_at: summary.plan.expires_at().map(Timestamp::from),
            state: summary.standing.into(),
            ends_at: summary.ends_at.map(Timestamp::from),
            store: summary.store.map(SubscriptionStore::from),
            management_url: summary.management_link.map(|link| link.as_str().to_owned()),
        }
    }
}

impl From<Standing> for SubscriptionState {
    fn from(standing: Standing) -> Self {
        match standing {
            Standing::None => Self::None,
            Standing::Trial => Self::Trial,
            Standing::Active => Self::Active,
            Standing::Ending => Self::Ending,
            Standing::PaymentProblem => Self::PaymentProblem,
        }
    }
}

impl From<Store> for SubscriptionStore {
    fn from(store: Store) -> Self {
        match store {
            Store::AppStore => Self::AppStore,
            Store::PlayStore => Self::PlayStore,
            Store::Promotional => Self::Promotional,
            Store::Unknown => Self::Unknown,
        }
    }
}

impl From<CustomerId> for SubscriptionCustomer {
    fn from(id: CustomerId) -> Self {
        Self {
            customer_id: id.expose().to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::FixedCode;
    use serde_json::to_value;

    use super::*;

    #[test]
    fn each_state_and_store_is_written_as_the_module_codes_it() {
        for standing in Standing::ALL {
            let written = to_value(SubscriptionState::from(*standing)).unwrap();
            assert_eq!(written, standing.code());
        }
        for store in Store::ALL {
            let written = to_value(SubscriptionStore::from(*store)).unwrap();
            assert_eq!(written, store.code());
        }
    }
}
