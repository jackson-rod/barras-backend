//! `Reading`: all that RevenueCat said of a person at once, and what becomes of a new one.

use barras_kernel::Plan;
use time::{Duration, OffsetDateTime};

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

/// The longest wait for the second reading of what a notice made us read.
const AFTER_A_NOTICE: Duration = Duration::hours(1);

/// How long the access without an end that a reading found outlives RevenueCat not knowing its
/// customer. One with an end lasts until that end.
const WITHOUT_END: Duration = Duration::days(14);

/// What made us read somebody. A notice may come before RevenueCat's own API tells the change it is
/// about, so what it made us read is read once more, by the job, whose reading asks for no other
/// (BAR-54 plan R3c).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    Notice,
    App,
    Job,
}

/// An answer on its way to the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewReading {
    pub started_at: OffsetDateTime,
    pub prompt: Prompt,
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
/// has run out, or 14 days after the reading that found it when it has no end, the answer is taken,
/// so that nobody is read again for ever (BAR-54 plan R7b).
pub fn decide(held: Option<&Reading>, new: NewReading) -> Decision {
    if held.is_some_and(|held| held.started_at > new.started_at) {
        return Decision::KeepLater;
    }
    let subscriptions = match new.answer {
        CustomerAnswer::Known(subscriptions) => subscriptions,
        CustomerAnswer::Unknown if keeps_pro(held, new.started_at) => return Decision::Refuse,
        CustomerAnswer::Unknown => Vec::new(),
    };
    let reading = Reading {
        started_at: new.started_at,
        subscriptions,
    };
    let next_read_at = match new.prompt {
        Prompt::Notice => {
            let again = reading.started_at.saturating_add(AFTER_A_NOTICE);
            Some(next_read(&reading).map_or(again, |next| next.min(again)))
        }
        Prompt::App | Prompt::Job => next_read(&reading),
    };
    Decision::Replace {
        reading,
        next_read_at,
    }
}

/// Whether what we hold puts them on Pro still, against RevenueCat's word that it knows nobody.
fn keeps_pro(held: Option<&Reading>, now: OffsetDateTime) -> bool {
    let plan = plan_of(held, now);
    let too_old = plan.expires_at().is_none()
        && held.is_some_and(|held| now >= held.started_at.saturating_add(WITHOUT_END));
    plan.plan() == Plan::Pro && !too_old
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
            prompt: Prompt::Job,
            answer: CustomerAnswer::Known(subscriptions),
        }
    }

    fn unknown(started_at: OffsetDateTime) -> NewReading {
        NewReading {
            started_at,
            prompt: Prompt::Job,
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
                    next_read_at: Some(at_hour(2 + 7 * 24)),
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

    fn endless() -> Subscription {
        Subscription {
            ends_at: None,
            ..subscription("a")
        }
    }

    #[test]
    fn access_without_an_end_is_kept_14_days_for_somebody_it_does_not_know_and_no_longer() {
        let granted = held(at_hour(1), vec![endless()]);
        let over = at_hour(1) + Duration::days(14);

        let within = decide(Some(&granted), unknown(over - Duration::nanoseconds(1)));

        assert_eq!(within, Decision::Refuse);
        assert_eq!(
            decide(Some(&granted), unknown(over)),
            Decision::Replace {
                reading: held(over, Vec::new()),
                next_read_at: None,
            }
        );
    }

    fn next_read_after(prompt: Prompt, subscriptions: Vec<Subscription>) -> Option<OffsetDateTime> {
        let new = NewReading {
            prompt,
            ..known(at_hour(2), subscriptions)
        };
        match decide(None, new) {
            Decision::Replace { next_read_at, .. } => next_read_at,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn what_a_notice_made_us_read_is_read_again_an_hour_later_at_most() {
        let soon = at_hour(2) + Duration::minutes(5);
        let ending_soon = Subscription {
            ends_at: Some(soon),
            ..subscription("a")
        };

        for (subscriptions, again) in [
            (vec![], at_hour(3)),
            (vec![subscription("a")], at_hour(3)),
            (vec![ending_soon], soon),
        ] {
            assert_eq!(next_read_after(Prompt::Notice, subscriptions), Some(again));
        }
        for prompt in [Prompt::App, Prompt::Job] {
            assert_eq!(next_read_after(prompt, vec![]), None);
        }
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
