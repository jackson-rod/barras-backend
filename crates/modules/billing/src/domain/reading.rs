//! `Reading`: all that RevenueCat said of a person at once, and what becomes of a new one.

use barras_kernel::Plan;
use time::OffsetDateTime;

use super::next_read::next_read;
use super::plan::plan_of;
use super::subscription::{PurchaseEnvironment, Subscription};

/// A person's subscriptions as one reading found them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// When the reading started, before RevenueCat was asked: what it says is no older.
    pub started_at: OffsetDateTime,
    pub subscriptions: Vec<Subscription>,
}

/// What RevenueCat answered about a customer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CustomerAnswer {
    /// It knows them, and these are all of their subscriptions, which may be none.
    Known(Vec<Subscription>),
    /// It does not know them: their app never opened its library.
    Unknown,
}

/// Whether the stores' test purchases count: in local and staging, never in production (BAR-53
/// spec §3.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestPurchases {
    Count,
    Drop,
}

impl CustomerAnswer {
    /// The answer with no test purchase in it where they do not count, so that none is ever stored
    /// (BAR-54 plan R6).
    pub fn counting(self, test_purchases: TestPurchases) -> Self {
        match (self, test_purchases) {
            (Self::Known(mut subscriptions), TestPurchases::Drop) => {
                subscriptions.retain(|subscription| {
                    subscription.environment == PurchaseEnvironment::Production
                });
                Self::Known(subscriptions)
            }
            (answer, _) => answer,
        }
    }
}

/// An answer on its way to the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewReading {
    pub started_at: OffsetDateTime,
    pub answer: CustomerAnswer,
}

/// What the store does with a new reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// It takes the place of all that was held, and the job reads the person again then.
    Replace {
        reading: Reading,
        next_read_at: Option<OffsetDateTime>,
    },
    /// The reading held started later: nothing is written.
    KeepLater,
    /// The answer cannot be believed: nothing is written, and the reading fails.
    Refuse,
}

/// What becomes of `new` for a person whose last reading is `held`. The store asks it under the
/// person's lock, so that two readings at once are decided one after the other (BAR-54 plan R4).
///
/// RevenueCat not knowing somebody is somebody without subscriptions, unless they are on Pro by
/// what we hold: a wrong project in the configuration must not take it from everybody. Once that Pro
/// has run out the answer is taken, so that nobody is read again for ever (BAR-54 plan R7b).
pub fn decide(held: Option<&Reading>, new: NewReading) -> Decision {
    if held.is_some_and(|held| held.started_at > new.started_at) {
        return Decision::KeepLater;
    }
    let subscriptions = match new.answer {
        CustomerAnswer::Known(subscriptions) => subscriptions,
        CustomerAnswer::Unknown if on_pro(held, new.started_at) => return Decision::Refuse,
        CustomerAnswer::Unknown => Vec::new(),
    };
    let reading = Reading {
        started_at: new.started_at,
        subscriptions,
    };
    let next_read_at = next_read(&reading);
    Decision::Replace {
        reading,
        next_read_at,
    }
}

fn on_pro(held: Option<&Reading>, now: OffsetDateTime) -> bool {
    plan_of(held, now).plan() == Plan::Pro
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;
    use crate::testing::{at_hour, subscription};

    fn held(started_at: OffsetDateTime, subscriptions: Vec<Subscription>) -> Reading {
        Reading {
            started_at,
            subscriptions,
        }
    }

    fn known(started_at: OffsetDateTime, subscriptions: Vec<Subscription>) -> NewReading {
        NewReading {
            started_at,
            answer: CustomerAnswer::Known(subscriptions),
        }
    }

    fn unknown(started_at: OffsetDateTime) -> NewReading {
        NewReading {
            started_at,
            answer: CustomerAnswer::Unknown,
        }
    }

    fn ended() -> Subscription {
        Subscription {
            gives_access: false,
            ..subscription("old")
        }
    }

    #[test]
    fn a_reading_replaces_all_that_was_held_and_says_when_to_read_again() {
        let before = held(at_hour(1), vec![subscription("a"), subscription("b")]);
        let subscriptions = vec![subscription("b")];

        for held in [None, Some(&before)] {
            assert_eq!(
                decide(held, known(at_hour(2), subscriptions.clone())),
                Decision::Replace {
                    reading: Reading {
                        started_at: at_hour(2),
                        subscriptions: subscriptions.clone(),
                    },
                    next_read_at: subscriptions[0].ends_at,
                }
            );
        }
    }

    #[test]
    fn a_reading_that_started_earlier_changes_nothing_and_one_of_the_same_time_replaces() {
        let later = held(at_hour(2), vec![subscription("a")]);
        let a_moment_before = at_hour(2) - Duration::nanoseconds(1);

        assert_eq!(
            decide(Some(&later), known(a_moment_before, Vec::new())),
            Decision::KeepLater
        );
        assert_eq!(
            decide(Some(&later), unknown(a_moment_before)),
            Decision::KeepLater,
            "a late answer is late before it is anything else"
        );
        assert!(matches!(
            decide(Some(&later), known(at_hour(2), Vec::new())),
            Decision::Replace { .. }
        ));
    }

    #[test]
    fn somebody_revenuecat_does_not_know_has_no_subscriptions() {
        let nothing = Decision::Replace {
            reading: held(at_hour(2), Vec::new()),
            next_read_at: None,
        };
        let lapsed = held(at_hour(1), vec![ended()]);

        assert_eq!(decide(None, unknown(at_hour(2))), nothing);
        assert_eq!(decide(Some(&lapsed), unknown(at_hour(2))), nothing);
    }

    #[test]
    fn somebody_revenuecat_does_not_know_while_we_hold_their_access_is_refused() {
        let paid = held(at_hour(1), vec![ended(), subscription("a")]);

        assert_eq!(decide(Some(&paid), unknown(at_hour(2))), Decision::Refuse);
    }

    #[test]
    fn once_the_access_we_hold_has_run_out_somebody_it_does_not_know_has_nothing() {
        let paid = held(at_hour(1), vec![subscription("a")]);
        let end = plan_of(Some(&paid), at_hour(2)).expires_at().unwrap();

        let in_force = decide(Some(&paid), unknown(end - Duration::nanoseconds(1)));
        assert_eq!(in_force, Decision::Refuse);
        assert_eq!(
            decide(Some(&paid), unknown(end)),
            Decision::Replace {
                reading: held(end, Vec::new()),
                next_read_at: None,
            }
        );
    }

    #[test]
    fn test_purchases_are_dropped_only_where_they_do_not_count() {
        let real = subscription("real");
        let test = Subscription {
            environment: PurchaseEnvironment::Test,
            ..subscription("test")
        };
        let answer = CustomerAnswer::Known(vec![test, real.clone()]);

        assert_eq!(answer.clone().counting(TestPurchases::Count), answer);
        assert_eq!(
            answer.counting(TestPurchases::Drop),
            CustomerAnswer::Known(vec![real])
        );
        assert_eq!(
            CustomerAnswer::Unknown.counting(TestPurchases::Drop),
            CustomerAnswer::Unknown
        );
    }
}
