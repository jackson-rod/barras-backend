//! Billing's jobs, run in process against a Postgres container and a recorded RevenueCat of each
//! test's own (BAR-54 plan, task 7): who is read and who is removed, and that a failure says
//! nobody's id. What a reading changes is the use cases' tests', and the rights of the role are
//! `int_roles`'s, of the Postgres adapter.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use barras_adapter_jobs::Job;
use barras_adapter_postgres::{DatabaseUrl, Pools, migrate};
use barras_adapter_providers::{
    ClientSettings, ProviderMetrics, RevenueCat, RevenueCatProject, SourceUrl, UserAgent,
};
use barras_billing::domain::reading::TestPurchases;
use barras_ingest::Dependencies;
use barras_ingest::subscriptions::{
    PACE, PruneBillingNotices, RemoveBillingCustomers, RenewSubscriptionsJob,
};
use barras_kernel::{Clock, FixedClock};
use barras_testkit::{PostgresContainer, RecordedSource};
use serde_json::Value;
use time::macros::datetime;
use time::{Duration, OffsetDateTime};
use tokio_util::sync::CancellationToken;

use crate::support::logged;

const ANA: &str = "01900000-0000-7000-8000-0000000000a1";
const ANA_THERE: &str = "a1a1a1a1-a1a1-41a1-a1a1-a1a1a1a1a1a1";
const GONE_THERE: &str = "c3c3c3c3-c3c3-43c3-a3c3-c3c3c3c3c3c3";

/// A database where Ana, whose Pro has just ended by what we hold, is due, somebody who deleted
/// their account waits to be removed, and a notice is older than 90 days and another is not; and
/// the jobs on it, asking the RevenueCat of a recording.
struct Night {
    database: PostgresContainer,
    jobs: [Arc<dyn Job>; 3],
    _source: RecordedSource,
}

impl Night {
    async fn start(recording: &str) -> Self {
        let clock = Arc::new(FixedClock::new(datetime!(2026-12-02 12:00 UTC)));
        Self::start_at(recording, clock).await
    }

    async fn start_at(recording: &str, clock: Arc<dyn Clock>) -> Self {
        let database = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(database.url()).unwrap();
        migrate(&url).await.unwrap();
        database.psql(&format!(
            "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ('{ANA}', 'ana@example.com', 'trader', now()); \
             INSERT INTO barras.billing_customers \
                 (user_id, customer_id, created_at, read_at, next_read_at) \
             VALUES ('{ANA}', '{ANA_THERE}', '2026-11-01Z', '2026-11-01Z', '2026-12-01Z'); \
             INSERT INTO barras.billing_removals (customer_id) \
             VALUES ('{GONE_THERE}'); \
             INSERT INTO barras.subscription_events (notice_id, kind, handled_at) \
             VALUES ('old', 'RENEWAL', '2026-09-01Z'), ('new', 'RENEWAL', '2026-12-01Z')"
        ));
        let source = RecordedSource::start(format!(
            "{}/tests/fixtures/revenuecat/{recording}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .await;
        let pools = Pools::new("e2e_subscriptions", &url, &url, NonZeroU32::new(2).unwrap());
        let dependencies = Dependencies::new(pools.clone()).unwrap();
        let metrics = ProviderMetrics::register(dependencies.metrics.registry()).unwrap();
        let revenuecat = RevenueCat::new(
            &SourceUrl::parse(&source.url()).unwrap(),
            &RevenueCatProject::parse("proj_test").unwrap(),
            "sk_test_key".to_owned(),
            &UserAgent::new("barras-ingest", "1.2.3").unwrap(),
            ClientSettings::default(),
            &metrics,
        )
        .unwrap();
        let revenuecat = Arc::new(revenuecat.paced(PACE));
        let jobs: [Arc<dyn Job>; 3] = [
            Arc::new(RenewSubscriptionsJob::new(
                &pools,
                revenuecat.clone(),
                TestPurchases::Drop,
                clock.clone(),
            )),
            Arc::new(RemoveBillingCustomers::new(
                &pools,
                revenuecat,
                clock.clone(),
            )),
            Arc::new(PruneBillingNotices::new(&pools, clock)),
        ];
        Self {
            database,
            jobs,
            _source: source,
        }
    }

    /// Each job run once: the code each failed with, if it did, and every line they logged.
    async fn run(&self) -> (Vec<Option<String>>, Vec<Value>) {
        logged(async {
            let mut codes = Vec::new();
            for job in &self.jobs {
                let run = job.run(CancellationToken::new()).await;
                codes.push(run.err().map(|error| error.code().to_owned()));
            }
            codes
        })
        .await
    }

    /// Who is still due, who still waits to be removed, and the notices kept.
    fn left(&self) -> String {
        self.database.psql(
            "SELECT (SELECT count(*) FROM barras.billing_customers \
                     WHERE next_read_at <= '2026-12-02Z') || ' ' || \
                    (SELECT count(*) FROM barras.billing_removals) || ' ' || \
                    (SELECT string_agg(notice_id, ',') FROM barras.subscription_events)",
        )
    }
}

fn is_silent_about_everybody(lines: &[Value]) {
    let log = lines.iter().map(Value::to_string).collect::<String>();
    for hidden in [ANA, ANA_THERE, GONE_THERE, "sk_test_key"] {
        assert!(!log.contains(hidden), "{hidden}: {log}");
    }
}

#[tokio::test]
async fn a_night_reads_who_is_due_asks_for_who_is_gone_and_forgets_the_old_notices() {
    let night = Night::start("renewed_and_removed").await;

    let (codes, lines) = night.run().await;

    assert_eq!(codes, [None, None, None], "{lines:?}");
    assert_eq!(night.left(), "0 1 new");
    assert_eq!(lines[0]["fields"]["read"], 1, "{lines:?}");
    assert_eq!(lines[1]["fields"]["asked"], 1, "{lines:?}");
    assert_eq!(lines[1]["fields"]["gone"], 0, "{lines:?}");
    assert_eq!(lines[2]["fields"]["deleted"], 1, "{lines:?}");
    is_silent_about_everybody(&lines);

    // The next night RevenueCat no longer knows them.
    let (codes, lines) = night.run().await;

    assert_eq!(codes, [None, None, None], "{lines:?}");
    assert_eq!(night.left(), "0 0 new");
    assert_eq!(lines[1]["fields"]["asked"], 0, "{lines:?}");
    assert_eq!(lines[1]["fields"]["gone"], 1, "{lines:?}");
    is_silent_about_everybody(&lines);
}

/// A clock by which every step takes 9 minutes.
struct SlowNight(Mutex<OffsetDateTime>);

impl Clock for SlowNight {
    fn now(&self) -> OffsetDateTime {
        let mut now = self.0.lock().unwrap();
        *now += Duration::minutes(9);
        *now
    }
}

#[tokio::test]
async fn a_run_whose_time_ends_with_people_still_due_warns_of_it() {
    let clock = SlowNight(Mutex::new(datetime!(2026-12-02 12:00 UTC)));
    let night = Night::start_at("never_asked", Arc::new(clock)).await;

    let (codes, lines) = night.run().await;

    assert_eq!(codes[0], None, "{lines:?}");
    assert_eq!(lines[0]["fields"]["read"], 0, "{lines:?}");
    assert_eq!(lines[1]["level"], "WARN", "{lines:?}");
    let message = lines[1]["fields"]["message"].as_str().unwrap();
    assert!(message.contains("people still due"), "{message}");
}

#[tokio::test]
async fn whoever_revenuecat_refuses_waits_an_hour_to_be_read_and_stays_to_be_removed() {
    let night = Night::start("refused").await;

    let (codes, lines) = night.run().await;

    let codes: Vec<_> = codes.iter().map(Option::as_deref).collect();
    assert_eq!(
        codes,
        [
            Some("SUBSCRIPTION_RENEWAL_FAILED"),
            Some("BILLING_REMOVAL_FAILED"),
            None
        ]
    );
    assert_eq!(night.left(), "0 1 new");
    let again = "SELECT next_read_at = '2026-12-02 13:00Z' FROM barras.billing_customers";
    assert_eq!(night.database.psql(again), "t");
    let warnings: Vec<&Value> = lines
        .iter()
        .filter(|line| line["level"] == "WARN")
        .map(|line| &line["fields"]["code"])
        .collect();
    assert_eq!(warnings, ["BILLING_UNAVAILABLE", "BILLING_UNAVAILABLE"]);
    is_silent_about_everybody(&lines);
}
