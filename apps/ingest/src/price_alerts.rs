//! The job that fires the price alerts that were reached and tells their people,
//! `check_price_alerts` (BAR-57 plan R6 to R10), on markets' `CheckPriceAlerts`: each minute, 20
//! seconds past it. Two of markets' ports are bridged here, since a module depends on no other: whose
//! plan includes the alerts is billing's to say, and the notices go through settings'
//! `SendNotification`. It runs while Expo is configured alone, so that no alert is fired that nobody
//! would hear of.

use std::collections::HashSet;
use std::num::NonZeroU8;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, RetryPolicy, Schedule};
use barras_adapter_postgres::{
    DeviceTokenRepository, MarketsReachedAlertRepository, Pools, PushTicketRepository,
    SubscriptionRepository,
};
use barras_adapter_providers::ClientSettings;
use barras_billing::application::GetPlans;
use barras_identity::domain::session::SessionLifetimes;
use barras_kernel::{AppError, Clock, Feature, UserId};
use barras_markets::application::CheckPriceAlerts;
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::reached_alert::{AlertNotice, NoticeText, ReachedAlert};
use barras_markets::ports::{AlertNotices, NoticesSent, TrackerPlans};
use barras_settings::application::{SendNotification, SendNotificationInput};
use barras_settings::domain::delivery::SendOutcome;
use barras_settings::domain::errors::SettingsError;
use barras_settings::domain::notification::{Notification, NotificationTexts};
use barras_settings::domain::notification_kind::NotificationKind;
use barras_settings::ports::PushSender;
use futures_util::{StreamExt, stream};
use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;

/// The code of a run that could not read the alerts or the plans, or mark a batch.
const PRICE_ALERTS_FAILED: &str = "PRICE_ALERTS_FAILED";

const EVERY: Duration = Duration::from_secs(60);

/// How far past the minute a run reads: the feed writes the minute that closed 10 seconds past it.
const AFTER_THE_MINUTE: time::Duration = time::Duration::seconds(20);

/// From when a run begins no batch: what is left waits for the next minute's.
const LAST_BATCH_AFTER: Duration = Duration::from_secs(40);

/// Enough for a batch begun last to be told whole while the push service answers each send as late as
/// its client waits for it: 13 rounds of 7 seconds at most, and some 20 for the database. What a run cut short had marked and not sent
/// is lost.
const DEADLINE: Duration = Duration::from_secs(150);

/// How many notices are sent at once.
const AT_ONCE: usize = 8;

/// How long the job's client waits for the push service: less than any other's, so that a service
/// that hangs holds a batch for less than its deadline.
pub const PUSH_CLIENT: ClientSettings = ClientSettings {
    connect_timeout: Duration::from_secs(2),
    request_timeout: Duration::from_secs(3),
    max_body_bytes: 1024 * 1024,
    attempts: 2,
    longest_retry_after: Duration::from_secs(1),
};

/// Fires the alerts reached, and tells their people. It tries a slot once: the next minute's run reads
/// the same bars again.
pub struct CheckAlerts {
    check: CheckPriceAlerts,
    clock: Arc<dyn Clock>,
}

impl CheckAlerts {
    pub fn new(pools: &Pools, sender: Arc<dyn PushSender>, clock: Arc<dyn Clock>) -> Self {
        let send = SendNotification {
            tokens: Arc::new(DeviceTokenRepository::new(
                pools,
                SessionLifetimes::STANDARD,
            )),
            sender,
            tickets: Arc::new(PushTicketRepository::new(pools)),
            clock: clock.clone(),
        };
        let plans = GetPlans {
            store: Arc::new(SubscriptionRepository::for_a_job(pools)),
            clock: clock.clone(),
        };
        Self {
            check: CheckPriceAlerts {
                alerts: Arc::new(MarketsReachedAlertRepository::new(pools)),
                plans: Arc::new(BilledTrackers(plans)),
                notices: Arc::new(PushedNotices(send)),
                clock: clock.clone(),
            },
            clock,
        }
    }

    async fn once_the_minute_is_written(&self) {
        let now = self.clock.now();
        let ready = now.truncate_to_minute() + AFTER_THE_MINUTE;
        sleep((ready - now).max(time::Duration::ZERO).unsigned_abs()).await;
    }
}

#[async_trait]
impl Job for CheckAlerts {
    fn name(&self) -> &'static str {
        "check_price_alerts"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Every(EVERY)
    }

    fn retry_policy(&self) -> RetryPolicy {
        RetryPolicy::new(EVERY, EVERY, NonZeroU8::MIN)
    }

    fn deadline(&self) -> Duration {
        DEADLINE
    }

    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError> {
        let began = Instant::now();
        let waited = cancel.run_until_cancelled(self.once_the_minute_is_written());
        if waited.await.is_none() {
            return Err(JobError::new(PRICE_ALERTS_FAILED));
        }
        let report = self.check.execute(&|| is_over(&cancel, began)).await;
        // Most minutes reach nothing, and say nothing.
        if report.reached > 0 {
            // Counts and codes alone: whose alerts they were stays out of the logs.
            tracing::info!(
                reached = report.reached,
                without_plan = report.without_plan,
                fired = report.fired,
                sent = report.sent,
                silent = report.silent,
                left = report.left,
                "the price alerts reached were fired"
            );
        }
        for (code, count) in report.failed {
            tracing::warn!(code, count, "notices of price alerts were not sent");
        }
        match (report.failure, report.put_back) {
            (Some(error), _) => Err(JobError::with_source(PRICE_ALERTS_FAILED, error)),
            (None, Some(_)) => Err(JobError::new(SettingsError::PUSH_REFUSED)),
            (None, None) => Ok(()),
        }
    }
}

/// Whether a run begins no other batch: it was cancelled, or is too near the next minute's.
fn is_over(cancel: &CancellationToken, began: Instant) -> bool {
    cancel.is_cancelled() || began.elapsed() >= LAST_BATCH_AFTER
}

/// Markets' `TrackerPlans`, bridged to billing's `GetPlans`.
struct BilledTrackers(GetPlans);

#[async_trait]
impl TrackerPlans for BilledTrackers {
    async fn with_the_tracker(
        &self,
        users: &HashSet<UserId>,
    ) -> Result<HashSet<UserId>, MarketsError> {
        let users: Vec<UserId> = users.iter().copied().collect();
        let plans = self.0.execute(&users).await;
        let plans = plans.map_err(|cause| MarketsError::Unavailable(Box::new(cause)))?;
        let now = self.0.clock.now();
        Ok(plans
            .into_iter()
            .filter(|(_, plan)| plan.allows(Feature::StockTracker, now))
            .map(|(user, _)| user)
            .collect())
    }
}

/// Markets' `AlertNotices`, bridged to settings' `SendNotification`.
struct PushedNotices(SendNotification);

impl PushedNotices {
    async fn tell(&self, alert: &ReachedAlert) -> Told {
        let input = SendNotificationInput {
            user: alert.user,
            kind: NotificationKind::PriceAlerts,
            texts: texts(alert.notice()),
        };
        match self.0.execute(input).await {
            Ok(outcome) => Told::of(outcome),
            Err(error) => Told {
                failed: vec![error.code()],
                credentials_refused: matches!(error, SettingsError::PushRefused(_)),
                ..Told::default()
            },
        }
    }
}

/// What came of one notice.
#[derive(Default)]
struct Told {
    sent: bool,
    failed: Vec<&'static str>,
    /// Whether Expo refused our credentials, and so the whole of it.
    credentials_refused: bool,
    /// The messages taken whose receipt will not be read.
    without_receipt: usize,
}

impl Told {
    fn of(outcome: SendOutcome) -> Self {
        match outcome {
            SendOutcome::KindOff | SendOutcome::NoToken => Self::default(),
            SendOutcome::Sent {
                taken,
                refused,
                tickets_left,
                ..
            } => Self {
                sent: taken > 0,
                failed: refused.iter().map(|refusal| refusal.code()).collect(),
                without_receipt: tickets_left,
                credentials_refused: false,
            },
        }
    }
}

#[async_trait]
impl AlertNotices for PushedNotices {
    async fn send(&self, alerts: &[ReachedAlert]) -> NoticesSent {
        // Collected first: the compiler cannot tell that a stream that maps borrowed alerts is `Send`.
        let telling: Vec<_> = alerts.iter().map(|alert| self.tell(alert)).collect();
        let told: Vec<Told> = stream::iter(telling)
            .buffer_unordered(AT_ONCE)
            .collect()
            .await;
        let mut notices = NoticesSent::default();
        let mut without_receipt = 0;
        for one in told {
            notices.sent += usize::from(one.sent);
            notices.silent += usize::from(!one.sent && one.failed.is_empty());
            notices.credentials_refused += usize::from(one.credentials_refused);
            without_receipt += one.without_receipt;
            for code in one.failed {
                *notices.failed.entry(code).or_default() += 1;
            }
        }
        if without_receipt > 0 {
            tracing::warn!(
                count = without_receipt,
                "the receipts of notices sent will not be read"
            );
        }
        notices
    }
}

fn texts(notice: AlertNotice) -> NotificationTexts {
    let text = |NoticeText { title, body }| Notification { title, body };
    NotificationTexts {
        es: text(notice.es),
        en: text(notice.en),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use barras_billing::testing::{Fakes as Billing, subscription};
    use barras_kernel::{FixedClock, SessionId, SystemClock};
    use barras_markets::testing::reached_alert;
    use barras_settings::domain::delivery::{Delivery, PushRefusal};
    use barras_settings::domain::language::Language;
    use barras_settings::domain::push_token::PushToken;
    use barras_settings::ports::{PushMessage, SessionToken, Targets};
    use barras_settings::testing::Fakes as Settings;

    use super::*;
    use crate::tests::closed_pools;

    fn token(n: u32) -> PushToken {
        PushToken::new(&format!("ExponentPushToken[phone-{n}]")).unwrap()
    }

    /// The person of `reached_alert(n)` has the phone `token(n)`, and chose what is given.
    fn phone(settings: &Settings, n: u32, choice: Option<bool>, language: Option<Language>) {
        let targets = Targets {
            choice,
            language,
            tokens: vec![SessionToken {
                session: SessionId::generate(),
                token: token(n),
            }],
        };
        let user = reached_alert(n).user;
        settings
            .device_tokens
            .set_targets(user, NotificationKind::PriceAlerts, targets);
    }

    #[tokio::test]
    async fn the_alerts_are_checked_each_minute_and_a_slot_is_tried_once() {
        let job = CheckAlerts::new(
            &closed_pools().await,
            Settings::default().push,
            Arc::new(SystemClock),
        );

        assert_eq!(job.name(), "check_price_alerts");
        assert_eq!(job.schedule(), Schedule::Every(EVERY));
        assert_eq!(job.retry_policy().tries(), NonZeroU8::MIN);
        assert_eq!(job.deadline(), DEADLINE);
    }

    // The worst the push service can make of a batch, from what the client waits: it must leave the
    // database a second a round at least before the deadline.
    #[test]
    fn a_batch_begun_last_has_the_time_to_be_told_whole() {
        // No backoff is longer than the one before the first retry, a quarter of a second.
        let waits = PUSH_CLIENT.longest_retry_after * (PUSH_CLIENT.attempts - 1);
        let one = PUSH_CLIENT.request_timeout * PUSH_CLIENT.attempts + waits;
        let rounds = u32::try_from(100_usize.div_ceil(AT_ONCE)).unwrap();

        let database = Duration::from_secs(1) * rounds;

        assert!(LAST_BATCH_AFTER + one * rounds + database < DEADLINE);
    }

    /// The job at `second` seconds past a minute, with a database that fails every use at once.
    async fn job_at(second: i64) -> CheckAlerts {
        let minute = time::OffsetDateTime::UNIX_EPOCH;
        let clock = FixedClock::new(minute + time::Duration::seconds(second));
        let sender = Settings::default().push;
        CheckAlerts::new(&closed_pools().await, sender, Arc::new(clock))
    }

    #[tokio::test(start_paused = true)]
    async fn a_run_reads_from_20_seconds_past_the_minute() {
        for (second, waited) in [(0, 20), (5, 15), (20, 0), (50, 0)] {
            let job = job_at(second).await;
            let began = Instant::now();

            let error = job.run(CancellationToken::new()).await.unwrap_err();

            assert_eq!(error.code(), PRICE_ALERTS_FAILED);
            assert_eq!(began.elapsed().as_secs(), waited, "{second}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn no_batch_begins_from_40_seconds_on_nor_once_cancelled() {
        let (cancel, began) = (CancellationToken::new(), Instant::now());
        for (at, over) in [(0, false), (39, false), (40, true), (41, true)] {
            tokio::time::advance(Duration::from_secs(at) - began.elapsed()).await;
            assert_eq!(is_over(&cancel, began), over, "{at}");
        }
        cancel.cancel();
        assert!(is_over(&cancel, Instant::now()));
    }

    #[tokio::test(start_paused = true)]
    async fn a_run_cancelled_while_it_waits_ends_at_once() {
        let (job, cancel) = (job_at(0).await, CancellationToken::new());
        cancel.cancel();
        let began = Instant::now();

        let error = job.run(cancel).await.unwrap_err();

        assert_eq!(error.code(), PRICE_ALERTS_FAILED);
        assert_eq!(began.elapsed(), Duration::ZERO);
    }

    #[tokio::test]
    async fn whoever_billing_has_on_pro_has_the_alerts() {
        let billing = Billing::default();
        let (ana, luis) = (billing.customer(1), billing.customer(2));
        billing.hold(ana, vec![subscription("a")]);
        let plans = BilledTrackers(billing.get_plans());
        let users = HashSet::from([ana.user, luis.user]);

        let with_it = plans.with_the_tracker(&users).await.unwrap();

        assert_eq!(with_it, HashSet::from([ana.user]));
        billing.database.outage.set(true);
        let error = plans.with_the_tracker(&users).await.unwrap_err();
        assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
    }

    #[tokio::test]
    async fn each_notice_goes_to_its_person_in_their_language_as_a_price_alert() {
        let settings = Settings::default();
        phone(&settings, 1, None, None);
        phone(&settings, 2, Some(true), Some(Language::En));
        let notices = PushedNotices(settings.send_notification());

        let sent = notices.send(&[reached_alert(1), reached_alert(2)]).await;

        assert_eq!(sent.sent, 2);
        let mut messages = settings.push.sends().concat();
        messages.sort_by(|one, other| one.token.as_str().cmp(other.token.as_str()));
        let said = messages.iter().map(|message| {
            let Notification { title, body } = &message.notification;
            (message.token.clone(), title.as_str(), body.as_str())
        });
        let expected = [
            (token(1), "Alerta de precio", "Bitcoin llegó a 100.000 USD."),
            (token(2), "Price alert", "Bitcoin reached 100,000 USD."),
        ];
        assert_eq!(said.collect::<Vec<_>>(), expected);
    }

    #[tokio::test]
    async fn what_came_of_each_notice_is_counted_and_a_failure_keeps_no_other_from_being_sent() {
        let settings = Settings::default();
        phone(&settings, 1, None, None);
        phone(&settings, 2, Some(false), None);
        phone(&settings, 4, None, None);
        phone(&settings, 5, None, None);
        settings.push.answer(token(4), Delivery::Unregistered);
        let refused = Delivery::Refused(PushRefusal::MessageRateExceeded);
        settings.push.answer(token(5), refused);
        let notices = PushedNotices(settings.send_notification());

        // The third has no phone.
        let sent = notices.send(&[1, 2, 3, 4, 5].map(reached_alert)).await;

        let expected = NoticesSent {
            sent: 1,
            silent: 3,
            failed: BTreeMap::from([("message_rate_exceeded", 1)]),
            credentials_refused: 0,
        };
        assert_eq!(sent, expected);

        settings.push.outage.set(true);
        let sent = notices.send(&[1, 5].map(reached_alert)).await;
        let expected = NoticesSent {
            failed: BTreeMap::from([("PUSH_UNAVAILABLE", 2)]),
            ..NoticesSent::default()
        };
        assert_eq!(sent, expected);
    }

    /// Takes each message after a second, and keeps the most it was sent at once.
    #[derive(Default)]
    struct Slow {
        now: AtomicUsize,
        most: AtomicUsize,
    }

    #[async_trait]
    impl PushSender for Slow {
        async fn send(&self, messages: &[PushMessage]) -> Result<Vec<Delivery>, SettingsError> {
            let now = self.now.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(now, Ordering::SeqCst);
            sleep(Duration::from_secs(1)).await;
            self.now.fetch_sub(1, Ordering::SeqCst);
            Ok(vec![Delivery::Taken(None); messages.len()])
        }
    }

    #[tokio::test(start_paused = true)]
    async fn eight_notices_are_sent_at_once() {
        let settings = Settings::default();
        let alerts: Vec<ReachedAlert> = (1..=20).map(reached_alert).collect();
        for n in 1..=20 {
            phone(&settings, n, None, None);
        }
        let sender = Arc::new(Slow::default());
        let mut send = settings.send_notification();
        send.sender = sender.clone();
        let sending = Instant::now();

        let sent = PushedNotices(send).send(&alerts).await;

        assert_eq!(sent.sent, 20);
        assert_eq!(sender.most.load(Ordering::SeqCst), AT_ONCE);
        assert_eq!(sending.elapsed().as_secs(), 3);
    }
}
