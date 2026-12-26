//! `Subscription`: what RevenueCat last said of one purchase that renews (BAR-54 plan R5).

use barras_kernel::fixed_code::FixedCode;
use time::OffsetDateTime;

use super::external_text::SubscriptionId;
use super::management_link::ManagementLink;

/// One subscription as RevenueCat says it is, and nothing of what we decide from it: `plan_of`
/// decides on each read, so that a change of our rules needs no migration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    pub id: SubscriptionId,
    /// RevenueCat's own word on whether it unlocks Pro. The plan follows it, whatever the state.
    pub gives_access: bool,
    /// The end of what is paid. None is one paused with no date to go on, or one without an end, as
    /// a grant; `gives_access` tells them apart.
    pub ends_at: Option<OffsetDateTime>,
    /// Whether the store will charge it again at its end. What RevenueCat adds and we do not know
    /// counts as no.
    pub renews: bool,
    pub state: SubscriptionState,
    pub store: Store,
    pub environment: PurchaseEnvironment,
    pub management_link: Option<ManagementLink>,
}

/// The state of a subscription, in RevenueCat's words. One it adds is `Unknown`, and no error
/// (BAR-54 plan R7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubscriptionState {
    Trialing,
    Active,
    Expired,
    InGracePeriod,
    InBillingRetry,
    Paused,
    Incomplete,
    Unknown,
}

impl SubscriptionState {
    /// Whether the store could not charge it and is trying again.
    pub const fn payment_failed(self) -> bool {
        matches!(self, Self::InGracePeriod | Self::InBillingRetry)
    }
}

impl FixedCode for SubscriptionState {
    const ALL: &'static [Self] = &[
        Self::Trialing,
        Self::Active,
        Self::Expired,
        Self::InGracePeriod,
        Self::InBillingRetry,
        Self::Paused,
        Self::Incomplete,
        Self::Unknown,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Trialing => "trialing",
            Self::Active => "active",
            Self::Expired => "expired",
            Self::InGracePeriod => "in_grace_period",
            Self::InBillingRetry => "in_billing_retry",
            Self::Paused => "paused",
            Self::Incomplete => "incomplete",
            Self::Unknown => "unknown",
        }
    }
}

/// Where it was bought: the two stores Barras sells in, or a grant made by hand at RevenueCat. Any
/// other is `Unknown`, and gives Pro all the same (BAR-54 plan R7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Store {
    AppStore,
    PlayStore,
    Promotional,
    Unknown,
}

impl FixedCode for Store {
    const ALL: &'static [Self] = &[
        Self::AppStore,
        Self::PlayStore,
        Self::Promotional,
        Self::Unknown,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::AppStore => "app_store",
            Self::PlayStore => "play_store",
            Self::Promotional => "promotional",
            Self::Unknown => "unknown",
        }
    }
}

/// Whether somebody paid. Whatever RevenueCat does not call production is a test, so that a word
/// it adds never gives Pro away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PurchaseEnvironment {
    Production,
    Test,
}

impl FixedCode for PurchaseEnvironment {
    const ALL: &'static [Self] = &[Self::Production, Self::Test];

    fn code(self) -> &'static str {
        match self {
            Self::Production => "production",
            Self::Test => "test",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn the_codes_are_these_in_this_order() {
        assert_catalog::<SubscriptionState>(
            &[
                "trialing",
                "active",
                "expired",
                "in_grace_period",
                "in_billing_retry",
                "paused",
                "incomplete",
                "unknown",
            ],
            "never",
        );
        assert_catalog::<Store>(
            &["app_store", "play_store", "promotional", "unknown"],
            "never",
        );
        assert_catalog::<PurchaseEnvironment>(&["production", "test"], "never");
    }

    #[test]
    fn the_payment_has_failed_in_the_grace_period_and_in_the_retries_alone() {
        let failed: Vec<_> = SubscriptionState::ALL
            .iter()
            .filter(|state| state.payment_failed())
            .collect();

        assert_eq!(
            failed,
            [
                &SubscriptionState::InGracePeriod,
                &SubscriptionState::InBillingRetry
            ]
        );
    }
}
