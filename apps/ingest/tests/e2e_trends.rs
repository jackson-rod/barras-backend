//! The job of the trends, `trend_scores`, run in process against containers of Postgres and Valkey
//! of its own and a fixed clock (BAR-38 plan, task 4): what it keeps in `barras.trends`, what it
//! publishes and when, and what it logs. The runner's part, the lock, the record and the retries, is
//! the sample job's tests'.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use barras_adapter_jobs::Job;
use barras_adapter_postgres::{
    DatabaseUrl, HeadlineRepository, MarketsTrendRepository, Pools, migrate,
};
use barras_adapter_redis::{Fanout, FanoutEvent, Valkey, ValkeyUrl};
use barras_ingest::trend_publisher::ValkeyTrendPublisher;
use barras_ingest::trends::TrendScores;
use barras_kernel::FixedClock;
use barras_testkit::{PostgresContainer, ValkeyContainer, closed_port};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::macros::datetime;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::support::logged;

/// Long enough for what Valkey sends at once, on a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

const NOW: OffsetDateTime = datetime!(2026-12-23 20:05 UTC);

const BITCOIN: &str = "01a295e5-e000-7000-8000-0000000a0001";

/// The last ranking, one instrument a line.
const RANKED: &str = "SELECT rank, symbol, score, reasons \
                      FROM barras.trends JOIN barras.instruments ON id = instrument_id \
                      ORDER BY rank";

/// A database where Bitcoin rose 6% and Ether 1%, quoted a minute before `NOW`, and one headline of
/// the hour before names Ether.
struct Trends {
    database: PostgresContainer,
    pools: Pools,
    clock: Arc<FixedClock>,
}

impl Trends {
    async fn start() -> Self {
        let database = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(database.url()).unwrap();
        migrate(&url).await.unwrap();
        database.psql(
            "INSERT INTO barras.quotes_latest \
             SELECT id, 100, CASE symbol WHEN 'BTC-USD' THEN 6 ELSE 1 END, 110, 90, 10, 1000, \
                    '2026-12-23 20:04Z' \
             FROM barras.instruments WHERE symbol IN ('BTC-USD', 'ETH-USD'); \
             INSERT INTO barras.headlines \
                 (id, source, title, link, published_at, fetched_at) \
             VALUES ('0193a5b8-7c2e-7d4f-8a1b-000000000001', 'el_espectador', \
                     'Un titular inventado', 'https://www.elespectador.com/economia/inventado/', \
                     '2026-12-23 19:05Z', '2026-12-23 19:06Z'); \
             INSERT INTO barras.headline_instruments (headline_id, instrument_id) \
             SELECT '0193a5b8-7c2e-7d4f-8a1b-000000000001', id \
             FROM barras.instruments WHERE symbol = 'ETH-USD'",
        );
        let pools = Pools::new("e2e_trends", &url, &url, NonZeroU32::new(2).unwrap());
        Self {
            database,
            pools,
            clock: Arc::new(FixedClock::new(NOW)),
        }
    }

    /// Moves the instrument's price by `percent`.
    fn moves(&self, symbol: &str, percent: i32) {
        self.database.psql(&format!(
            "UPDATE barras.quotes_latest SET change_24h = {percent} FROM barras.instruments \
             WHERE id = instrument_id AND symbol = '{symbol}'"
        ));
    }

    /// The job as a process that starts makes it, publishing on `valkey`.
    fn job(&self, valkey: &Valkey) -> TrendScores {
        TrendScores::new(
            Arc::new(MarketsTrendRepository::new(&self.pools)),
            Arc::new(HeadlineRepository::new(&self.pools)),
            Arc::new(ValkeyTrendPublisher::new(valkey.clone())),
            self.clock.clone(),
        )
    }

    /// A run at `now`, which succeeds: the level and the fields of each line it logs.
    async fn run_at(&self, now: OffsetDateTime, job: &TrendScores) -> Vec<Value> {
        self.clock.set(now);
        let (run, lines) = logged(job.run(CancellationToken::new())).await;
        run.unwrap();
        let told = |line: &Value| json!([line["level"], line["fields"]]);
        lines.iter().map(told).collect()
    }
}

fn valkey_at(url: &str) -> Valkey {
    Valkey::new(&ValkeyUrl::parse(url).unwrap()).unwrap()
}

/// The line of a run that ranked both instruments. Whole, so no line names a price.
fn scored(published: bool) -> Value {
    let message = "the trends were scored";
    json!(["INFO", { "message": message, "scored": 2, "published": published }])
}

async fn next(fanout: &mut Fanout) -> FanoutEvent {
    let next = timeout(PATIENCE, fanout.next()).await;
    next.expect("the fan-out said nothing").unwrap()
}

/// The time and the data of the next top published.
async fn next_top(fanout: &mut Fanout) -> (OffsetDateTime, Value) {
    match next(fanout).await {
        FanoutEvent::Trend(trend) => (trend.at, trend.data),
        other => panic!("not a trend: {other:?}"),
    }
}

#[tokio::test]
async fn a_run_keeps_the_ranking_and_publishes_its_top_only_when_the_order_changes() {
    let trends = Trends::start().await;
    let container = ValkeyContainer::start().await;
    let valkey = valkey_at(container.url());
    let mut fanout = valkey.fanout().unwrap();
    assert!(matches!(next(&mut fanout).await, FanoutEvent::Subscribed));
    let ether = trends
        .database
        .psql("SELECT id FROM barras.instruments WHERE symbol = 'ETH-USD'");
    let minutes = |count| NOW + time::Duration::minutes(count);
    let job = trends.job(&valkey);

    assert_eq!(trends.run_at(NOW, &job).await, [scored(true)]);
    assert_eq!(
        trends.database.psql(RANKED),
        "1|BTC-USD|60|{PRICE_UP}\n2|ETH-USD|40|{IN_THE_NEWS}"
    );
    trends.moves("BTC-USD", 7);
    assert_eq!(trends.run_at(minutes(1), &job).await, [scored(false)]);
    trends.moves("ETH-USD", -9);
    assert_eq!(trends.run_at(minutes(2), &job).await, [scored(true)]);
    assert_eq!(
        trends.database.psql(RANKED),
        "1|ETH-USD|80|{PRICE_DOWN,IN_THE_NEWS}\n2|BTC-USD|20|{PRICE_UP}"
    );

    // The second top follows the first, so the run between them published none.
    assert_eq!(
        next_top(&mut fanout).await,
        (
            NOW,
            json!({
                "computedAt": "2026-12-23T20:05:00.000Z",
                "items": [
                    { "instrumentId": BITCOIN, "symbol": "BTC-USD", "score": 60, "rank": 1 },
                    { "instrumentId": ether, "symbol": "ETH-USD", "score": 40, "rank": 2 },
                ],
            })
        )
    );
    assert_eq!(
        next_top(&mut fanout).await,
        (
            minutes(2),
            json!({
                "computedAt": "2026-12-23T20:07:00.000Z",
                "items": [
                    { "instrumentId": ether, "symbol": "ETH-USD", "score": 80, "rank": 1 },
                    { "instrumentId": BITCOIN, "symbol": "BTC-USD", "score": 20, "rank": 2 },
                ],
            })
        )
    );
}

#[tokio::test]
async fn with_valkey_down_the_run_succeeds_and_keeps_the_ranking_with_a_warning() {
    let trends = Trends::start().await;
    let valkey = valkey_at(&format!("redis://127.0.0.1:{}", closed_port()));

    let lines = trends.run_at(NOW, &trends.job(&valkey)).await;

    let [warning, told] = lines.as_slice() else {
        panic!("not two lines: {lines:?}");
    };
    assert_eq!(warning[0], "WARN");
    let fields = &warning[1];
    assert_eq!(fields["message"], "the top of the trends was not published");
    assert_eq!(fields["code"], "MARKETS_UNAVAILABLE");
    assert!(fields["error"].is_string(), "{fields}");
    assert_eq!(*told, scored(false));
    assert_eq!(
        trends.database.psql(RANKED),
        "1|BTC-USD|60|{PRICE_UP}\n2|ETH-USD|40|{IN_THE_NEWS}"
    );
}
