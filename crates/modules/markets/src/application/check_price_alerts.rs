//! `CheckPriceAlerts`: fires the alerts that were reached, and has their people told (BAR-57 plan R6
//! to R10).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::MarketsError;
use crate::domain::reached_alert::ReachedAlert;
use crate::ports::{AlertNotices, NoticesSent, ReachedAlertStore, TrackerPlans};

/// How many alerts are marked at once, and so the most whose notice a run cut short loses.
const BATCH: usize = 100;

/// Marks a batch as fired, then sends it, so that each notice is sent once or not at all. A batch of
/// which surely nobody was told is put back.
pub struct CheckPriceAlerts {
    pub alerts: Arc<dyn ReachedAlertStore>,
    pub plans: Arc<dyn TrackerPlans>,
    pub notices: Arc<dyn AlertNotices>,
    pub clock: Arc<dyn Clock>,
}

/// What a run did, in counts alone.
#[derive(Debug, Default)]
pub struct CheckPriceAlertsOutput {
    pub reached: usize,
    /// Those of people whose plan does not include the alerts, which wait on.
    pub without_plan: usize,
    pub fired: usize,
    pub sent: usize,
    pub silent: usize,
    pub failed: BTreeMap<&'static str, usize>,
    /// Those of the batches not begun, which the next run takes.
    pub left: usize,
    /// How many of a batch were put back to wait, when our credentials were refused and the run ended
    /// there.
    pub put_back: Option<usize>,
    /// Why the run ended early, if it did; what the counts say was done all the same.
    pub failure: Option<MarketsError>,
}

impl CheckPriceAlerts {
    /// Begins no batch once `stopped` says so.
    pub async fn execute(&self, stopped: &(dyn Fn() -> bool + Sync)) -> CheckPriceAlertsOutput {
        let mut output = CheckPriceAlertsOutput::default();
        if let Err(error) = self.check(&mut output, stopped).await {
            output.failure = Some(error);
        }
        output
    }

    async fn check(
        &self,
        output: &mut CheckPriceAlertsOutput,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Result<(), MarketsError> {
        let mut reached = self.alerts.reached(self.clock.now()).await?;
        output.reached = reached.len();
        if reached.is_empty() {
            return Ok(());
        }
        let users: HashSet<UserId> = reached.iter().map(|alert| alert.user).collect();
        let with_it = self.plans.with_the_tracker(&users).await?;
        // Before any batch is cut, so that however many there are they take no one's place.
        reached.retain(|alert| with_it.contains(&alert.user));
        output.without_plan = output.reached - reached.len();
        output.left = reached.len();
        for batch in reached.chunks(BATCH) {
            if stopped() {
                break;
            }
            if !self.tell(batch, output).await? {
                break;
            }
        }
        Ok(())
    }

    /// Marks a batch and has its people told. Answers whether another may begin: what is marked is not
    /// sent again, so a service that takes nothing must not take them all.
    async fn tell(
        &self,
        batch: &[ReachedAlert],
        output: &mut CheckPriceAlertsOutput,
    ) -> Result<bool, MarketsError> {
        let now = self.clock.now();
        let fired = self.alerts.fire(batch, now).await?;
        output.left -= batch.len();
        output.fired += fired.len();
        let to_tell: Vec<ReachedAlert> = batch
            .iter()
            .filter(|alert| fired.contains(&alert.id))
            .cloned()
            .collect();
        let told = self.notices.send(&to_tell).await;
        let (none_taken, untold) = (told.none_taken(), told.surely_untold());
        output.add(told);
        if untold {
            let put_back = self.alerts.put_back(&to_tell, now).await?;
            output.fired -= put_back;
            output.left += put_back;
            output.put_back = Some(put_back);
        }
        Ok(!none_taken)
    }
}

impl CheckPriceAlertsOutput {
    fn add(&mut self, told: NoticesSent) {
        self.sent += told.sent;
        self.silent += told.silent;
        for (code, count) in told.failed {
            *self.failed.entry(code).or_default() += count;
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::testing::{FakeAlertNotices, FakeReachedAlerts, FakeTrackerPlans, reached_alert};

    struct Checked {
        alerts: Arc<FakeReachedAlerts>,
        plans: Arc<FakeTrackerPlans>,
        notices: Arc<FakeAlertNotices>,
    }

    impl Checked {
        /// The alerts numbered from `first` to `last` were reached, each of a person on Pro.
        fn of(first: u32, last: u32) -> Self {
            let alerts: Vec<ReachedAlert> = (first..=last).map(reached_alert).collect();
            Self {
                plans: Arc::new(FakeTrackerPlans::of(alerts.iter().map(|alert| alert.user))),
                alerts: Arc::new(FakeReachedAlerts::of(alerts)),
                notices: Arc::default(),
            }
        }

        async fn run(&self, stopped: &(dyn Fn() -> bool + Sync)) -> CheckPriceAlertsOutput {
            let check = CheckPriceAlerts {
                alerts: self.alerts.clone(),
                plans: self.plans.clone(),
                notices: self.notices.clone(),
                clock: self.alerts.clock.clone(),
            };
            check.execute(stopped).await
        }
    }

    #[tokio::test]
    async fn an_alert_reached_is_fired_and_told_once() {
        let checked = Checked::of(1, 2);

        let first = checked.run(&|| false).await;
        let second = checked.run(&|| false).await;

        assert!(first.failure.is_none());
        assert_eq!((first.reached, first.fired, first.sent), (2, 2, 2));
        assert_eq!((second.reached, second.fired, second.sent), (0, 0, 0));
        assert_eq!(
            checked.notices.sent(),
            [vec![reached_alert(1), reached_alert(2)]]
        );
    }

    // They come back every minute while the price stays past them, and they were there first.
    #[tokio::test]
    async fn however_many_alerts_of_people_without_pro_were_reached_one_on_pro_fires_that_minute() {
        let checked = Checked::of(5_000, 5_000);
        for n in 1..5_000 {
            checked.alerts.reach(reached_alert(n));
        }

        let output = checked.run(&|| false).await;

        assert_eq!((output.reached, output.without_plan), (5_000, 4_999));
        assert_eq!((output.fired, output.sent, output.left), (1, 1, 0));
        assert_eq!(checked.notices.sent(), [vec![reached_alert(5_000)]]);
        // The plans of them all, asked for at once, and the others wait on.
        assert_eq!(checked.plans.asked(), [5_000]);
        assert_eq!(checked.alerts.waiting(), 4_999);
    }

    #[tokio::test]
    async fn with_nothing_reached_no_plan_is_asked_for() {
        let checked = Checked::of(1, 0);

        let output = checked.run(&|| false).await;

        assert!(output.failure.is_none());
        assert_eq!(checked.plans.asked(), []);
        assert!(checked.notices.sent().is_empty());
    }

    #[tokio::test]
    async fn at_most_100_are_marked_before_their_notices_are_sent() {
        let checked = Checked::of(1, 250);

        let output = checked.run(&|| false).await;

        assert_eq!((output.fired, output.sent, output.left), (250, 250, 0));
        let sizes: Vec<usize> = checked.notices.sent().iter().map(Vec::len).collect();
        assert_eq!(sizes, [100, 100, 50]);
    }

    #[tokio::test]
    async fn once_stopped_no_batch_begins_and_the_rest_waits_for_the_next_run() {
        let checked = Checked::of(1, 250);

        let output = checked.run(&|| !checked.notices.sent().is_empty()).await;

        assert_eq!((output.fired, output.sent, output.left), (100, 100, 150));
        assert_eq!(checked.alerts.waiting(), 150);
    }

    #[tokio::test]
    async fn an_alert_turned_on_again_since_it_was_read_is_neither_fired_nor_told() {
        let checked = Checked::of(1, 2);
        checked.alerts.turn_on_once_read(reached_alert(1).id);

        let output = checked.run(&|| false).await;

        assert_eq!((output.reached, output.fired, output.sent), (2, 1, 1));
        assert_eq!(checked.notices.sent(), [vec![reached_alert(2)]]);
        assert_eq!(checked.alerts.waiting(), 1);
    }

    #[tokio::test]
    async fn a_service_that_takes_nothing_loses_one_batch_and_no_more() {
        let checked = Checked::of(1, 250);
        checked.notices.fail_with("PUSH_UNAVAILABLE");

        let output = checked.run(&|| false).await;

        assert!(output.failure.is_none());
        assert_eq!((output.fired, output.sent, output.left), (100, 0, 150));
        assert_eq!(output.failed, BTreeMap::from([("PUSH_UNAVAILABLE", 100)]));
        assert_eq!((output.put_back, checked.alerts.waiting()), (None, 150));
    }

    #[tokio::test]
    async fn a_batch_refused_for_our_credentials_waits_again_and_the_next_run_tells_it() {
        let checked = Checked::of(1, 250);
        checked.notices.refuse_credentials(100);

        let output = checked.run(&|| false).await;

        assert!(output.failure.is_none());
        assert_eq!((output.fired, output.left), (0, 250));
        assert_eq!(output.failed, BTreeMap::from([("PUSH_REFUSED", 100)]));
        assert_eq!(
            (output.put_back, checked.alerts.waiting()),
            (Some(100), 250)
        );
        checked.notices.take();
        assert_eq!(checked.run(&|| false).await.sent, 250);
    }

    // One of them may have gone out, and nothing tells which.
    #[tokio::test]
    async fn a_batch_of_which_one_failed_otherwise_is_not_put_back() {
        let checked = Checked::of(1, 250);
        checked.notices.refuse_credentials(99);

        let output = checked.run(&|| false).await;

        assert_eq!((output.put_back, output.fired), (None, 100));
        assert_eq!(checked.alerts.waiting(), 150);
    }

    #[tokio::test]
    async fn a_batch_of_which_one_was_sent_is_not_put_back() {
        let refused = NoticesSent {
            failed: BTreeMap::from([("PUSH_REFUSED", 2)]),
            credentials_refused: 2,
            ..NoticesSent::default()
        };
        assert!(refused.surely_untold());

        let one_sent = NoticesSent { sent: 1, ..refused };

        assert!(!one_sent.surely_untold());
        assert!(!NoticesSent::default().surely_untold());
    }

    #[tokio::test]
    async fn notices_that_nobody_would_hear_stop_nothing() {
        let checked = Checked::of(1, 150);
        checked.notices.silence();

        let output = checked.run(&|| false).await;

        assert_eq!((output.fired, output.silent, output.left), (150, 150, 0));
    }

    #[tokio::test]
    async fn a_store_or_plans_out_of_reach_fire_nothing_and_say_why() {
        let store = Checked::of(1, 1);
        store.alerts.outage.set(true);
        let plans = Checked::of(1, 1);
        plans.plans.outage.set(true);

        for checked in [store, plans] {
            let output = checked.run(&|| false).await;

            assert_eq!(output.failure.unwrap().code(), "MARKETS_UNAVAILABLE");
            assert_eq!(output.fired, 0);
            assert!(checked.notices.sent().is_empty());
        }
    }
}
