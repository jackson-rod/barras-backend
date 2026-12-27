//! `next_read`: when the hourly job reads a person again (BAR-54 plan R3c).

use time::{Duration, OffsetDateTime};

use super::reading::Reading;
use super::subscription::Subscription;

/// The wait for one with a failed payment, and for one past its end that RevenueCat still says gives
/// access: under the 24 hours for which either keeps Pro, so that a reading lost costs nobody.
const UNSETTLED: Duration = Duration::hours(12);

/// The longest wait for one that gives access: a refund or a transfer whose notice was lost costs a
/// week of Pro, and not the year that was paid, nor for ever where there is no end.
const AT_MOST: Duration = Duration::weeks(1);

/// When to read the person again, by the subscription that asks for it first; `None` when none
/// does, since only a notice or the app can bring news then.
pub fn next_read(reading: &Reading) -> Option<OffsetDateTime> {
    reading
        .subscriptions
        .iter()
        .filter_map(|subscription| next_read_of(subscription, reading.started_at))
        .min()
}

fn next_read_of(subscription: &Subscription, read_at: OffsetDateTime) -> Option<OffsetDateTime> {
    // Before the access: the store may still charge one that has lost it, and that notice may be
    // lost too.
    if subscription.state.payment_failed() {
        return Some(read_at.saturating_add(UNSETTLED));
    }
    if !subscription.gives_access {
        return None;
    }
    match subscription.ends_at {
        None => Some(read_at.saturating_add(AT_MOST)),
        Some(ends_at) if ends_at > read_at => Some(ends_at.min(read_at.saturating_add(AT_MOST))),
        Some(_) => Some(read_at.saturating_add(UNSETTLED)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::subscription::SubscriptionState;
    use crate::testing::{at_hour, subscription};

    const READ: i64 = 10;

    fn hour_of(subscriptions: &[Subscription]) -> Option<OffsetDateTime> {
        next_read(&Reading {
            started_at: at_hour(READ),
            subscriptions: subscriptions.to_vec(),
        })
    }

    fn ending(hour: i64) -> Subscription {
        Subscription {
            ends_at: Some(at_hour(hour)),
            ..subscription("a")
        }
    }

    #[test]
    fn one_that_gives_access_is_read_at_its_end() {
        assert_eq!(hour_of(&[ending(20)]), Some(at_hour(20)));
    }

    #[test]
    fn one_whose_end_is_far_is_read_a_week_later() {
        let week = READ + 7 * 24;

        assert_eq!(hour_of(&[ending(week)]), Some(at_hour(week)));
        assert_eq!(hour_of(&[ending(week + 1)]), Some(at_hour(week)));
        assert_eq!(hour_of(&[ending(365 * 24)]), Some(at_hour(week)));
    }

    #[test]
    fn one_read_at_or_past_its_end_that_still_gives_access_is_read_12_hours_later() {
        assert_eq!(hour_of(&[ending(READ)]), Some(at_hour(READ + 12)));
        assert_eq!(hour_of(&[ending(2)]), Some(at_hour(READ + 12)));
    }

    #[test]
    fn one_with_a_failed_payment_is_read_12_hours_later_whatever_its_end_or_its_access() {
        for state in [
            SubscriptionState::InGracePeriod,
            SubscriptionState::InBillingRetry,
        ] {
            for ends_at in [Some(at_hour(11)), Some(at_hour(500)), None] {
                for gives_access in [true, false] {
                    let failed = Subscription {
                        state,
                        ends_at,
                        gives_access,
                        ..subscription("a")
                    };
                    assert_eq!(hour_of(&[failed]), Some(at_hour(READ + 12)));
                }
            }
        }
    }

    #[test]
    fn one_without_an_end_is_read_a_week_later() {
        let endless = Subscription {
            ends_at: None,
            ..subscription("a")
        };

        assert_eq!(hour_of(&[endless]), Some(at_hour(READ + 7 * 24)));
    }

    #[test]
    fn one_that_gives_no_access_and_awaits_no_payment_is_never_read_again() {
        let ended = Subscription {
            gives_access: false,
            state: SubscriptionState::Expired,
            ..ending(20)
        };

        assert_eq!(hour_of(&[]), None);
        assert_eq!(hour_of(&[ended]), None);
    }

    #[test]
    fn of_several_the_first_to_ask_decides() {
        assert_eq!(hour_of(&[ending(30), ending(20)]), Some(at_hour(20)));
    }
}
