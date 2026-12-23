//! The job of the capital snapshots, run in process against a Postgres container of each test's own
//! and a clock the test sets (BAR-25 plan S4, S6): the day a run writes, whatever the hour, and
//! what it logs; and a linked investment at the market's close of that day. What a row holds is the repository's tests', and the runner's part, the lock, the
//! record and the retries, the sample job's.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_jobs::Job;
use barras_adapter_postgres::{
    CapitalSnapshotRepository, DatabaseUrl, MarketsBarRepository, Pools, migrate,
};
use barras_ingest::snapshots::CapitalSnapshots;
use barras_kernel::FixedClock;
use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::macros::datetime;
use tokio_util::sync::CancellationToken;

use crate::support::logged;

/// The person of the tests, and one whose holdings fit no amount.
const PERSON: &str = "01900000-0000-7000-8000-000000000001";
const BEYOND: &str = "01900000-0000-7000-8000-000000000002";

/// A database of the test's own, with every migration applied, and the job on it.
struct Capital {
    database: PostgresContainer,
    clock: Arc<FixedClock>,
    job: CapitalSnapshots,
}

impl Capital {
    /// With `PERSON`, who holds 1,000.50 COP in a bank account.
    async fn start() -> Self {
        let database = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(database.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("e2e_snapshots", &url, &url, NonZeroU32::new(2).unwrap());
        let clock = Arc::new(FixedClock::new(OffsetDateTime::UNIX_EPOCH));
        let job = CapitalSnapshots::new(
            Arc::new(CapitalSnapshotRepository::new(&pools)),
            Arc::new(MarketsBarRepository::new(&pools)),
            Arc::clone(&clock) as _,
        );
        let capital = Self {
            database,
            clock,
            job,
        };
        capital.person(PERSON);
        capital.account(PERSON, "1000.50");
        capital
    }

    fn person(&self, id: &str) {
        self.database.psql(&format!(
            "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ('{id}', '{id}@example.com', 'trader', now())"
        ));
    }

    /// A bank account of `person` in COP that holds `balance`.
    fn account(&self, person: &str, balance: &str) {
        self.database.psql(&format!(
            "INSERT INTO barras.accounts \
                 (id, user_id, name, kind, institution, currency, balance, created_at, updated_at) \
             VALUES (uuidv7(), '{person}', 'Ahorros', 'bank', 'nu', 'COP', {balance}, now(), now())"
        ));
    }

    /// Runs the job once at `now`, and gives the lines it logged.
    async fn run_at(&self, now: OffsetDateTime) -> Vec<Value> {
        self.clock.set(now);
        let (run, lines) = logged(self.job.run(CancellationToken::new())).await;
        run.unwrap();
        lines
    }

    /// The days with a row, in order.
    fn days(&self) -> Vec<String> {
        self.database
            .psql("SELECT DISTINCT day FROM barras.capital_snapshots ORDER BY day")
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

#[tokio::test]
async fn a_run_writes_the_day_before_its_own_in_bogota_whatever_the_hour() {
    let capital = Capital::start().await;

    // At its time; hours later, as a catch-up at start does; and minutes early, as a binary does
    // that starts between midnight and the slot.
    capital.run_at(datetime!(2026-12-10 00:05 -5)).await;
    assert_eq!(capital.days(), ["2026-12-09"]);
    capital.run_at(datetime!(2026-12-12 15:00 -5)).await;
    assert_eq!(capital.days(), ["2026-12-09", "2026-12-11"]);
    capital.run_at(datetime!(2026-12-14 00:02 -5)).await;
    assert_eq!(capital.days(), ["2026-12-09", "2026-12-11", "2026-12-13"]);
}

// The run is 10 hours late: the bar of the minute before midnight closes the day it writes, not the
// newest one.
#[tokio::test]
async fn a_linked_investment_is_recorded_at_the_market_s_close_of_the_day() {
    let capital = Capital::start().await;
    capital.database.psql(&format!(
        "INSERT INTO barras.market_bars
         SELECT id, '1m', starts_at::timestamptz, close, close, close, close, 1
         FROM barras.instruments,
              (VALUES ('2026-12-18 23:59-05', 88250.55), ('2026-12-19 00:00-05', 1))
              AS bar (starts_at, close)
         WHERE symbol = 'BTC-USD';
         INSERT INTO barras.investments
             (id, user_id, name, class, institution, currency, instrument_id, quantity, last_price,
              value, created_at, updated_at)
         SELECT uuidv7(), '{PERSON}', 'Bitcoin', 'crypto', 'binance', 'USD', id, 0.1, 50000, 5000,
                now(), now()
         FROM barras.instruments WHERE symbol = 'BTC-USD'"
    ));

    capital.run_at(datetime!(2026-12-19 10:00 -5)).await;

    let rows = capital
        .database
        .psql("SELECT day, class, amount FROM barras.capital_snapshots ORDER BY class");
    assert_eq!(
        rows.lines().collect::<Vec<_>>(),
        ["2026-12-18|bank|1000.50", "2026-12-18|crypto|8825.06"]
    );
}

#[tokio::test]
async fn the_day_turns_at_midnight_in_bogota_not_in_utc() {
    let capital = Capital::start().await;

    capital.run_at(datetime!(2026-12-19 04:59:59 UTC)).await;
    assert_eq!(capital.days(), ["2026-12-17"]);
    capital.run_at(datetime!(2026-12-19 05:00:00 UTC)).await;
    assert_eq!(capital.days(), ["2026-12-17", "2026-12-18"]);
}

#[tokio::test]
async fn a_run_logs_its_day_and_its_counts_and_warns_of_the_people_left_out_by_their_number_alone()
{
    let capital = Capital::start().await;
    capital.person(BEYOND);
    capital.account(BEYOND, "900000000000000000");
    capital.account(BEYOND, "900000000000000000");

    let lines = capital.run_at(datetime!(2026-12-19 00:05 -5)).await;

    let [warned, written] = lines.as_slice() else {
        panic!("not two lines: {lines:?}");
    };
    // The whole of each line's fields: no id, and no amount.
    assert_eq!(warned["level"], "WARN", "{warned}");
    assert_eq!(
        warned["fields"],
        json!({
            "message": "people were left out of the capital snapshots",
            "day": "2026-12-18",
            "people": 1,
        })
    );
    assert_eq!(written["level"], "INFO", "{written}");
    assert_eq!(
        written["fields"],
        json!({
            "message": "the capital snapshots were written",
            "day": "2026-12-18",
            "rows": 1,
        })
    );
}

#[tokio::test]
async fn a_second_run_of_a_day_writes_nothing_and_with_no_one_left_out_warns_of_nothing() {
    let capital = Capital::start().await;
    capital.run_at(datetime!(2026-12-19 00:05 -5)).await;

    let lines = capital.run_at(datetime!(2026-12-19 15:00 -5)).await;

    let [written] = lines.as_slice() else {
        panic!("not one line: {lines:?}");
    };
    assert_eq!(
        written["fields"]["message"],
        "the capital snapshots were written"
    );
    assert_eq!(written["fields"]["rows"], 0);
    assert_eq!(capital.days(), ["2026-12-18"]);
}
