//! `plan_of`: the one function that says which plan a person is on (BAR-54 plan R3).

use barras_kernel::{Entitlements, Plan};
use time::{Duration, OffsetDateTime};

use super::reading::Reading;
use super::subscription::Subscription;

/// How long one that will renew keeps Pro past its end, in case the news of the renewal is late
/// (BAR-53 spec §3.5).
const RENEWAL_MARGIN: Duration = Duration::hours(24);

/// How long, at least, one with a failed payment keeps Pro after a reading that says it gives
/// access: RevenueCat does not say whether the end it gives counts the days the store allows
/// (BAR-54 plan R3b).
const FAILED_PAYMENT_MARGIN: Duration = Duration::hours(24);

/// When the access a subscription gives ends. The order is the rule: a later end wins, and none
/// wins over all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum AccessEnd {
    At(OffsetDateTime),
    Never,
}

impl AccessEnd {
    fn is_ahead_of(self, now: OffsetDateTime) -> bool {
        self > Self::At(now)
    }

    fn expires_at(self) -> Option<OffsetDateTime> {
        match self {
            Self::At(end) => Some(end),
            Self::Never => None,
        }
    }
}

/// Until when `subscription`, as a reading that started at `read_at` found it, gives access; `None`
/// when it gives none.
fn access_end(subscription: &Subscription, read_at: OffsetDateTime) -> Option<AccessEnd> {
    if !subscription.gives_access {
        return None;
    }
    let Some(ends_at) = subscription.ends_at else {
        return Some(AccessEnd::Never);
    };
    // Saturating: the end is RevenueCat's, and an absurd one must not panic.
    let mut end = ends_at;
    if subscription.renews {
        end = end.saturating_add(RENEWAL_MARGIN);
    }
    if subscription.state.payment_failed() {
        end = end.max(read_at.saturating_add(FAILED_PAYMENT_MARGIN));
    }
    Some(AccessEnd::At(end))
}

/// The subscription that gives the plan at `now`, the one that ends last, and when Pro ends by it.
/// The inner `None` is a Pro that does not end.
pub(super) fn in_force(
    reading: &Reading,
    now: OffsetDateTime,
) -> Option<(&Subscription, Option<OffsetDateTime>)> {
    reading
        .subscriptions
        .iter()
        .filter_map(|subscription| {
            access_end(subscription, reading.started_at).map(|end| (subscription, end))
        })
        .filter(|(_, end)| end.is_ahead_of(now))
        .max_by_key(|(_, end)| *end)
        .map(|(subscription, end)| (subscription, end.expires_at()))
}

/// The plan at `now` of a person whose last reading is `reading`, and its end, which the access
/// token carries. Somebody never read is on Lite.
pub fn plan_of(reading: Option<&Reading>, now: OffsetDateTime) -> Entitlements {
    match reading.and_then(|reading| in_force(reading, now)) {
        Some((_, expires_at)) => Entitlements::new(Plan::Pro, expires_at),
        None => Entitlements::lite(),
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::FixedCode;

    use super::*;
    use crate::domain::subscription::{Store, SubscriptionState};
    use crate::testing::{at_hour, subscription};

    /// The hour at which each reading of these tests started.
    const READ: i64 = 10;

    fn plan_at(hour: i64, subscriptions: &[Subscription]) -> Entitlements {
        let reading = Reading {
            started_at: at_hour(READ),
            subscriptions: subscriptions.to_vec(),
        };
        plan_of(Some(&reading), at_hour(hour))
    }

    fn pro_until(hour: i64) -> Entitlements {
        Entitlements::new(Plan::Pro, Some(at_hour(hour)))
    }

    /// One that gives access until `hour` and will not renew.
    fn cancelled(hour: i64) -> Subscription {
        Subscription {
            ends_at: Some(at_hour(hour)),
            renews: false,
            ..subscription("cancelled")
        }
    }

    fn renewing(hour: i64) -> Subscription {
        Subscription {
            renews: true,
            ..cancelled(hour)
        }
    }

    #[test]
    fn nobody_read_and_nobody_with_a_subscription_is_on_pro() {
        assert_eq!(plan_of(None, at_hour(0)), Entitlements::lite());
        assert_eq!(plan_at(11, &[]), Entitlements::lite());
    }

    #[test]
    fn one_that_will_not_renew_ends_on_time() {
        assert_eq!(plan_at(19, &[cancelled(20)]), pro_until(20));
        assert_eq!(plan_at(20, &[cancelled(20)]), Entitlements::lite());
    }

    #[test]
    fn one_that_will_renew_ends_24_hours_after_its_end() {
        assert_eq!(plan_at(19, &[renewing(20)]), pro_until(44));
        assert_eq!(plan_at(43, &[renewing(20)]), pro_until(44));
        assert_eq!(plan_at(44, &[renewing(20)]), Entitlements::lite());
    }

    #[test]
    fn one_without_an_end_does_not_end_and_wins_over_all() {
        let endless = Subscription {
            ends_at: None,
            ..cancelled(0)
        };
        let pro = Entitlements::new(Plan::Pro, None);

        assert_eq!(plan_at(9_000, std::slice::from_ref(&endless)), pro);
        assert_eq!(plan_at(11, &[endless, renewing(9_000)]), pro);
    }

    #[test]
    fn of_two_the_one_that_ends_last_wins_in_either_order() {
        assert_eq!(plan_at(11, &[cancelled(20), cancelled(30)]), pro_until(30));
        assert_eq!(plan_at(11, &[cancelled(30), cancelled(20)]), pro_until(30));
        // The 24 hours count: the first ends at 44.
        assert_eq!(plan_at(11, &[renewing(20), cancelled(30)]), pro_until(44));
    }

    #[test]
    fn access_and_not_the_state_or_the_store_decides() {
        for state in SubscriptionState::ALL {
            for store in Store::ALL {
                let with_access = Subscription {
                    state: *state,
                    store: *store,
                    ..cancelled(90)
                };
                let without = Subscription {
                    gives_access: false,
                    ..with_access.clone()
                };

                assert_eq!(plan_at(11, &[with_access]), pro_until(90), "{state:?}");
                assert_eq!(plan_at(11, &[without]), Entitlements::lite(), "{state:?}");
            }
        }
    }

    #[test]
    fn a_failed_payment_keeps_pro_for_at_least_24_hours_after_the_reading() {
        for state in [
            SubscriptionState::InGracePeriod,
            SubscriptionState::InBillingRetry,
        ] {
            let failed = |subscription: Subscription| Subscription {
                state,
                ..subscription
            };

            assert_eq!(plan_at(11, &[failed(cancelled(5))]), pro_until(READ + 24));
            assert_eq!(
                plan_at(READ + 24, &[failed(cancelled(5))]),
                Entitlements::lite()
            );
            assert_eq!(plan_at(11, &[failed(renewing(5))]), pro_until(READ + 24));
            // An end further away stands.
            assert_eq!(plan_at(11, &[failed(cancelled(90))]), pro_until(90));
            let refused = Subscription {
                gives_access: false,
                ..failed(cancelled(90))
            };
            assert_eq!(plan_at(11, &[refused]), Entitlements::lite());
        }
    }

    #[test]
    fn an_end_at_the_edge_of_the_calendar_does_not_panic() {
        let edge = Subscription {
            ends_at: Some(time::macros::datetime!(9999-12-31 23:00 UTC)),
            ..renewing(0)
        };

        assert_eq!(plan_at(11, &[edge]).plan(), Plan::Pro);
    }
}
