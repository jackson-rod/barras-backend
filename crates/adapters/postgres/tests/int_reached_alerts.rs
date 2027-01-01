//! The price alerts as the job that fires them reads and marks them, in a real Postgres of each
//! test's own (BAR-57 plan R6, R7, R9): which minutes reach an alert, by their highs and their lows,
//! after a restart and over a gap too; and a batch marked once, by two runs at once, and never an
//! alert turned on again since it was read.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod ledger;

use barras_adapter_postgres::{MarketsReachedAlertRepository, Pools};
use barras_kernel::{AppError, Currency, UserId};
use barras_markets::domain::market_number::MarketPrice;
use barras_markets::domain::price_alert::PriceAlertId;
use barras_markets::domain::reached_alert::ReachedAlert;
use barras_markets::ports::ReachedAlertStore;
use ledger::{Held, Ledger, at, out_of_reach};
use std::num::NonZeroU32;
use time::{Duration, OffsetDateTime};

const BITCOIN: &str = "01a295e5-e000-7000-8000-0000000a0001";
const ETHEREUM: &str = "01a295e5-e000-7000-8000-0000000a0002";

/// When each run reads: 20 seconds past a minute, whose bar is not there yet.
fn now() -> OffsetDateTime {
    at(0) + Duration::seconds(20)
}

struct Stored {
    ledger: Ledger,
    alerts: MarketsReachedAlertRepository,
    user: UserId,
}

impl Stored {
    async fn start() -> Self {
        let ledger = Ledger::start().await;
        Self {
            alerts: MarketsReachedAlertRepository::new(&ledger.primary_alone()),
            user: ledger.user().await,
            ledger,
        }
    }

    /// The bar of Bitcoin that starts `minutes` from the tests' time.
    fn bar(&self, minutes: i64, high: u32, low: u32) {
        self.bar_of(BITCOIN, "1m", minutes, high, low);
    }

    fn bar_of(&self, instrument: &str, interval: &str, minutes: i64, high: u32, low: u32) {
        self.ledger.script(&format!(
            "INSERT INTO barras.market_bars \
                 (instrument_id, interval, starts_at, open, high, low, close, volume) \
             VALUES ('{instrument}', '{interval}', '{}', {low}, {high}, {low}, {low}, 1);",
            at(minutes)
        ));
    }

    /// An alert of Bitcoin turned on at `on`.
    fn alert(&self, on: OffsetDateTime, direction: &str, price: u32) -> PriceAlertId {
        let id = PriceAlertId::generate();
        self.ledger.script(&format!(
            "INSERT INTO barras.price_alerts (id, user_id, instrument_id, price, direction, state, \
                 turned_on_at, created_at, updated_at) \
             VALUES ('{id}', '{}', '{BITCOIN}', {price}, '{direction}', 'waiting', '{on}', '{on}', \
                     '{on}');",
            self.user
        ));
        id
    }

    async fn reached(&self) -> Vec<ReachedAlert> {
        self.alerts.reached(now()).await.unwrap()
    }

    async fn ids_reached(&self) -> Vec<PriceAlertId> {
        self.reached().await.iter().map(|alert| alert.id).collect()
    }

    fn state_of(&self, id: PriceAlertId) -> String {
        let read = format!(
            "SELECT state, fired_at = '{}' FROM barras.price_alerts WHERE id = '{id}';",
            now()
        );
        self.ledger.script(&read).trim().to_owned()
    }
}

#[tokio::test]
async fn a_peak_within_a_minute_reaches_an_alert_and_the_side_it_is_asked_from_counts() {
    let stored = Stored::start().await;
    // It opened and closed at 90, and touched 100 in between.
    stored.bar(-5, 100, 90);
    let on = at(-10);
    let rises = stored.alert(on, "above", 100);
    stored.alert(on, "above", 101);
    let falls = stored.alert(on + Duration::SECOND, "below", 90);
    stored.alert(on, "below", 89);

    let reached = stored.reached().await;

    let expected = ReachedAlert {
        id: rises,
        user: stored.user,
        turned_on_at: on,
        name: "Bitcoin".to_owned(),
        price: MarketPrice::parse("100").unwrap(),
        currency: Currency::USD,
    };
    assert_eq!(reached[0], expected);
    assert_eq!(
        reached.iter().map(|one| one.id).collect::<Vec<_>>(),
        [rises, falls]
    );
}

#[tokio::test]
async fn only_the_minutes_that_start_from_the_moment_it_was_turned_on_reach_an_alert() {
    let stored = Stored::start().await;
    stored.bar(-6, 200, 100);
    stored.bar(-5, 150, 100);
    stored.bar(-4, 120, 100);
    let tick = Duration::microseconds(1);
    let with_the_bar = stored.alert(at(-6), "above", 200);
    let just_after = stored.alert(at(-6) + tick, "above", 200);
    let next_minute = stored.alert(at(-6) + tick, "above", 150);
    let before_it = stored.alert(at(-5) - tick, "above", 150);

    let reached = stored.ids_reached().await;

    assert_eq!(reached, [with_the_bar, next_minute, before_it]);
    assert!(!reached.contains(&just_after));
}

// A restart loses nothing, and a swing that came back is still a price reached.
#[tokio::test]
async fn a_peak_is_found_for_a_thousand_minutes_whatever_came_after() {
    let stored = Stored::start().await;
    stored.bar(-1_001, 300, 100);
    stored.bar(-1_000, 200, 100);
    stored.bar(-999, 110, 100);
    stored.bar(-1, 110, 100);
    let at_the_edge = stored.alert(at(-5_000), "above", 200);
    stored.alert(at(-5_000), "above", 300);

    assert_eq!(stored.ids_reached().await, [at_the_edge]);
}

#[tokio::test]
async fn minutes_without_a_bar_hide_no_later_peak_nor_the_ones_of_another_interval_or_pair() {
    let stored = Stored::start().await;
    // None for the minute it is looked at from, nor for the two after.
    let over_a_gap = stored.alert(at(-9) - Duration::SECOND, "above", 150);
    stored.bar(-6, 150, 100);
    stored.alert(at(-9), "above", 160);
    stored.bar_of(BITCOIN, "1h", -8, 900, 1);
    stored.bar_of(ETHEREUM, "1m", -8, 900, 1);
    // Turned on in the minute under way, and ahead of every bar.
    stored.alert(at(0) + Duration::SECOND, "above", 1);

    assert_eq!(stored.ids_reached().await, [over_a_gap]);
}

#[tokio::test]
async fn an_alert_fires_once_and_a_price_that_swings_around_it_says_nothing_more() {
    let stored = Stored::start().await;
    stored.bar(-3, 110, 90);
    let id = stored.alert(at(-5), "above", 100);
    let reached = stored.reached().await;

    let fired = stored.alerts.fire(&reached, now()).await.unwrap();

    assert_eq!(fired, [id]);
    assert_eq!(stored.state_of(id), "fired|t");
    stored.bar(-2, 90, 80);
    stored.bar(-1, 120, 80);
    assert_eq!(stored.reached().await, []);
    assert_eq!(stored.alerts.fire(&reached, now()).await.unwrap(), []);
}

#[tokio::test]
async fn an_alert_turned_on_again_since_it_was_read_still_waits() {
    let stored = Stored::start().await;
    stored.bar(-3, 110, 90);
    let id = stored.alert(at(-5), "above", 100);
    let reached = stored.reached().await;
    stored.ledger.script(&format!(
        "UPDATE barras.price_alerts SET turned_on_at = '{}';",
        at(-1)
    ));

    assert_eq!(stored.alerts.fire(&reached, now()).await.unwrap(), []);
    assert!(stored.state_of(id).starts_with("waiting"));
}

// Nobody was told of them, so they wait as if they had never fired.
#[tokio::test]
async fn an_alert_put_back_waits_since_it_was_turned_on_and_is_reached_again() {
    let stored = Stored::start().await;
    stored.bar(-3, 110, 90);
    let id = stored.alert(at(-5), "above", 100);
    let reached = stored.reached().await;
    stored.alerts.fire(&reached, now()).await.unwrap();

    assert_eq!(stored.alerts.put_back(&reached, now()).await.unwrap(), 1);

    assert_eq!(stored.state_of(id), "waiting|");
    assert_eq!(stored.reached().await, reached);
    assert_eq!(stored.alerts.put_back(&reached, now()).await.unwrap(), 0);
}

#[tokio::test]
async fn an_alert_fired_at_another_time_turned_on_again_or_held_is_not_put_back() {
    let stored = Stored::start().await;
    stored.bar(-3, 110, 90);
    let [earlier, again, held] =
        [0, 1, 2].map(|seconds| stored.alert(at(-5) + Duration::seconds(seconds), "above", 100));
    let reached = stored.reached().await;
    stored.alerts.fire(&reached, now()).await.unwrap();
    stored.ledger.script(&format!(
        "UPDATE barras.price_alerts SET fired_at = fired_at - interval '1 minute' WHERE id = '{earlier}'; \
         UPDATE barras.price_alerts SET turned_on_at = '{}' WHERE id = '{again}';",
        at(-1)
    ));
    let statement = "SELECT FROM barras.price_alerts WHERE id = ANY($1) FOR UPDATE";
    let holder = Held::on(&stored.ledger, statement, &[held.as_uuid()]).await;

    assert_eq!(stored.alerts.put_back(&reached, now()).await.unwrap(), 0);

    holder.release().await;
    for id in [earlier, again, held] {
        assert!(stored.state_of(id).starts_with("fired"));
    }
}

#[tokio::test]
async fn two_runs_at_once_mark_each_alert_once() {
    let stored = Stored::start().await;
    stored.bar(-3, 110, 90);
    for seconds in 0..50 {
        stored.alert(at(-9) + Duration::seconds(seconds), "above", 100);
    }
    let reached = stored.reached().await;

    let (one, other) = tokio::join!(
        stored.alerts.fire(&reached, now()),
        stored.alerts.fire(&reached, now()),
    );

    let mut fired = [one.unwrap(), other.unwrap()].concat();
    fired.sort();
    let mut all: Vec<PriceAlertId> = reached.iter().map(|alert| alert.id).collect();
    all.sort();
    assert_eq!(all.len(), 50);
    assert_eq!(fired, all);
}

#[tokio::test]
async fn an_alert_that_another_step_holds_is_passed_over_without_a_wait() {
    let stored = Stored::start().await;
    stored.bar(-3, 110, 90);
    let held = stored.alert(at(-5), "above", 100);
    let free = stored.alert(at(-5), "above", 100);
    let reached = stored.reached().await;
    let statement = "SELECT FROM barras.price_alerts WHERE id = ANY($1) FOR UPDATE";
    let holder = Held::on(&stored.ledger, statement, &[held.as_uuid()]).await;

    let fired = stored.alerts.fire(&reached, now()).await.unwrap();

    assert_eq!(fired, [free]);
    holder.release().await;
    assert!(stored.state_of(held).starts_with("waiting"));
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage() {
    let (url, one) = (out_of_reach(), NonZeroU32::MIN);
    let alerts = MarketsReachedAlertRepository::new(&Pools::new("barras-ingest", &url, &url, one));

    let read = alerts.reached(now()).await.unwrap_err();
    let fired = alerts.fire(&[], now()).await.unwrap_err();

    let put_back = alerts.put_back(&[], now()).await.unwrap_err();

    for failure in [read, fired, put_back] {
        assert_eq!(failure.code(), "MARKETS_UNAVAILABLE");
    }
}
