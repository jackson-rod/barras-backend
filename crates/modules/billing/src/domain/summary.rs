//! `SubscriptionSummary`: what a person is told of their subscription (BAR-53 spec §3.17).

use barras_kernel::Entitlements;
use barras_kernel::fixed_code::FixedCode;
use time::OffsetDateTime;

use super::management_link::ManagementLink;
use super::plan::{in_force, plan_of};
use super::reading::Reading;
use super::subscription::{Store, Subscription, SubscriptionState};

/// How a person's subscription stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Standing {
    None,
    Trial,
    Active,
    /// It gives Pro until its end, and will not renew.
    Ending,
    /// The store could not charge it.
    PaymentProblem,
}

impl FixedCode for Standing {
    const ALL: &'static [Self] = &[
        Self::None,
        Self::Trial,
        Self::Active,
        Self::Ending,
        Self::PaymentProblem,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Trial => "trial",
            Self::Active => "active",
            Self::Ending => "ending",
            Self::PaymentProblem => "payment_problem",
        }
    }
}

/// The plan, and the subscription it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionSummary {
    /// The plan in force and its end, as the access token carries them: the end counts the 24
    /// hours of one that will renew.
    pub plan: Entitlements,
    pub standing: Standing,
    /// When the store renews or ends it, without those hours.
    pub ends_at: Option<OffsetDateTime>,
    pub store: Option<Store>,
    pub management_link: Option<ManagementLink>,
}

/// What a person whose last reading is `reading` is told at `now`: of the subscription that gives
/// them Pro, or else of one whose payment failed, since its store still tries to charge it and its
/// link is where to pay or cancel.
pub fn summary_of(reading: Option<&Reading>, now: OffsetDateTime) -> SubscriptionSummary {
    let shown = reading.and_then(|reading| {
        in_force(reading, now)
            .map(|(subscription, _)| subscription)
            .or_else(|| unpaid(reading))
    });
    SubscriptionSummary {
        plan: plan_of(reading, now),
        standing: shown.map_or(Standing::None, standing_of),
        ends_at: shown.and_then(|subscription| subscription.ends_at),
        store: shown.map(|subscription| subscription.store),
        management_link: shown.and_then(|subscription| subscription.management_link.clone()),
    }
}

fn unpaid(reading: &Reading) -> Option<&Subscription> {
    reading
        .subscriptions
        .iter()
        .find(|subscription| subscription.state.payment_failed())
}

fn standing_of(subscription: &Subscription) -> Standing {
    if subscription.state.payment_failed() {
        Standing::PaymentProblem
    } else if !subscription.renews && subscription.ends_at.is_some() {
        Standing::Ending
    } else if subscription.state == SubscriptionState::Trialing {
        Standing::Trial
    } else {
        Standing::Active
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Plan;
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;
    use crate::testing::{at_hour, subscription};

    fn summary(subscriptions: Vec<Subscription>) -> SubscriptionSummary {
        let reading = Reading {
            started_at: at_hour(0),
            subscriptions,
        };
        summary_of(Some(&reading), at_hour(1))
    }

    fn in_state(state: SubscriptionState) -> Subscription {
        Subscription {
            state,
            ..subscription("a")
        }
    }

    #[test]
    fn the_codes_are_these_in_this_order() {
        assert_catalog::<Standing>(
            &["none", "trial", "active", "ending", "payment_problem"],
            "never",
        );
    }

    #[test]
    fn nobody_read_and_nobody_with_access_has_none() {
        let none = SubscriptionSummary {
            plan: Entitlements::lite(),
            standing: Standing::None,
            ends_at: None,
            store: None,
            management_link: None,
        };
        let expired = Subscription {
            gives_access: false,
            ..in_state(SubscriptionState::Expired)
        };

        assert_eq!(summary_of(None, at_hour(1)), none);
        assert_eq!(summary(vec![]), none);
        assert_eq!(summary(vec![expired]), none);
    }

    #[test]
    fn it_tells_of_the_subscription_that_gives_the_plan() {
        let short = Subscription {
            ends_at: Some(at_hour(2)),
            store: Store::PlayStore,
            ..subscription("short")
        };
        let long = subscription("long");

        let told = summary(vec![long.clone(), short]);

        assert_eq!(told.plan.plan(), Plan::Pro);
        assert_eq!(told.standing, Standing::Active);
        assert_eq!(told.ends_at, long.ends_at);
        assert_ne!(told.plan.expires_at(), long.ends_at, "24 hours more");
        assert_eq!(told.store, Some(Store::AppStore));
        assert_eq!(told.management_link, long.management_link);
    }

    #[test]
    fn a_trial_is_one_until_somebody_cancels_it() {
        let trial = in_state(SubscriptionState::Trialing);
        let cancelled = Subscription {
            renews: false,
            ..trial.clone()
        };

        assert_eq!(summary(vec![trial]).standing, Standing::Trial);
        assert_eq!(summary(vec![cancelled]).standing, Standing::Ending);
    }

    #[test]
    fn one_without_an_end_is_active_though_it_never_renews() {
        let endless = Subscription {
            ends_at: None,
            renews: false,
            ..subscription("a")
        };

        assert_eq!(summary(vec![endless]).standing, Standing::Active);
    }

    #[test]
    fn a_failed_payment_is_told_with_its_link_with_pro_and_without() {
        let with_access = in_state(SubscriptionState::InGracePeriod);
        let without = Subscription {
            gives_access: false,
            ..in_state(SubscriptionState::InBillingRetry)
        };

        for (failed, plan) in [(with_access, Plan::Pro), (without, Plan::Lite)] {
            let told = summary(vec![failed.clone()]);

            assert_eq!(told.standing, Standing::PaymentProblem);
            assert_eq!(told.plan.plan(), plan);
            assert_eq!(told.management_link, failed.management_link);
        }
    }

    #[test]
    fn a_paid_one_hides_the_failed_payment_of_another() {
        let failed = Subscription {
            gives_access: false,
            ..in_state(SubscriptionState::InBillingRetry)
        };

        let told = summary(vec![failed, subscription("paid")]);

        assert_eq!(told.standing, Standing::Active);
    }
}
