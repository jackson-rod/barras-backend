//! The latest quotes and the bars in Postgres, against a real one in a container of each test's
//! own: the numbers at the bounds of markets' types read back as they were; a quote that lands late
//! changes nothing; 50 quotes and 1,000 bars, each in one write; what is stored of the bars, holes
//! included; the closes of a day at its edges; the prune at its boundary; the tables' refusals; the pool each repository takes; and
//! every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{
    DatabaseUrl, MarketsBarRepository, MarketsQuoteRepository, Pools, migrate,
};
use barras_kernel::{AppError, InstrumentId};
use barras_markets::domain::bar::{Bar, BarFigures, InstrumentBar, InstrumentClose};
use barras_markets::domain::bar_coverage::StoredBars;
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::market_change::MarketChange;
use barras_markets::domain::market_number::{MarketNumber, MarketPrice};
use barras_markets::domain::market_quote::MarketQuote;
use barras_markets::ports::{BarStore, QuoteStore};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::macros::{date, datetime};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// 10:07 in Bogotá.
const NOW: OffsetDateTime = datetime!(2026-12-21 15:07:30 UTC);

/// The largest number markets holds, of 28 digits, and the smallest over 0.
const LARGEST: &str = "999999999999999999.9999999999";
const SMALLEST: &str = "0.000000000000000001";

const UNAVAILABLE: &str = "MARKETS_UNAVAILABLE";

struct Stored {
    container: PostgresContainer,
    quotes: MarketsQuoteRepository,
    bars: MarketsBarRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        // The read pool reaches nothing, so every test shows that both take the primary.
        let pools = pools(&url, &out_of_reach());
        Self {
            quotes: MarketsQuoteRepository::new(&pools),
            bars: MarketsBarRepository::new(&pools),
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    /// The ids of the catalog's instruments, in their order.
    async fn catalog(&self) -> Vec<InstrumentId> {
        let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM barras.instruments ORDER BY id")
            .fetch_all(&mut self.connect().await)
            .await
            .unwrap();
        ids.into_iter().map(InstrumentId::from_uuid).collect()
    }

    /// Stores the bars of an instrument that start at each of the times.
    async fn store(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        starts: impl IntoIterator<Item = OffsetDateTime>,
    ) {
        let bars: Vec<InstrumentBar> = starts
            .into_iter()
            .map(|start| bar(instrument, interval, start, "2"))
            .collect();
        self.bars.save(&bars).await.unwrap();
    }

    /// What is stored of one instrument, by interval.
    async fn coverage(&self, instrument: InstrumentId) -> Vec<(BarInterval, StoredBars)> {
        let mut coverage = self.bars.coverage(&[instrument], NOW).await.unwrap();
        coverage.sort_by_key(|covered| covered.interval);
        coverage
            .into_iter()
            .map(|covered| {
                assert_eq!(covered.instrument, instrument);
                (covered.interval, covered.stored)
            })
            .collect()
    }

    /// The constraint that refuses the statement; none when it passes.
    async fn refusal(&self, statement: &str) -> Option<String> {
        let ran = sqlx::query(sqlx::AssertSqlSafe(statement.to_owned()))
            .execute(&mut self.connect().await)
            .await;
        let refused = ran.err()?;
        let constraint = refused.as_database_error().unwrap().constraint();
        Some(constraint.unwrap().to_owned())
    }
}

fn pools(primary: &DatabaseUrl, read: &DatabaseUrl) -> Pools {
    Pools::new("barras-ingest", primary, read, NonZeroU32::new(4).unwrap())
}

/// A URL at which no database answers.
fn out_of_reach() -> DatabaseUrl {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    DatabaseUrl::parse(&url).unwrap()
}

fn number(text: &str) -> MarketNumber {
    MarketNumber::parse(text).unwrap()
}

/// A bar whose four prices are `price`, and its volume too.
fn bar(
    instrument: InstrumentId,
    interval: BarInterval,
    starts_at: OffsetDateTime,
    price: &str,
) -> InstrumentBar {
    let volume = number(price);
    let price = MarketPrice::parse(price).unwrap();
    let figures = BarFigures {
        open: price,
        high: price,
        low: price,
        close: price,
        volume,
    };
    InstrumentBar {
        instrument,
        bar: Bar::new(interval, starts_at, figures).unwrap(),
    }
}

fn quote(instrument: InstrumentId, price: &str, at: OffsetDateTime) -> MarketQuote {
    MarketQuote {
        instrument,
        price: MarketPrice::parse(price).unwrap(),
        change_24h: MarketChange::new(Decimal::new(-150, 2)).unwrap(),
        high_24h: number("4"),
        low_24h: number("1"),
        volume_24h: number("10"),
        quote_volume_24h: number("20.5"),
        at,
    }
}

/// `count` starts, each a step after the one before, the last at `last`.
fn up_to(
    interval: BarInterval,
    last: OffsetDateTime,
    count: u32,
) -> impl Iterator<Item = OffsetDateTime> {
    (0..count)
        .rev()
        .map(move |back| last - interval.duration() * back)
}

type QuoteNumbers = (Decimal, Decimal, Decimal, Decimal, Decimal, Decimal);

#[tokio::test]
async fn the_figures_of_a_quote_at_their_bounds_read_back_each_in_its_column() {
    let stored = Stored::start().await;
    let instrument = stored.catalog().await[0];
    // 10^18 less one hundredth, the largest change.
    let largest_change = Decimal::from_i128_with_scale(99_999_999_999_999_999_999, 2);

    // The second takes the first's place, every figure and the time with it.
    let later = NOW + Duration::SECOND;
    for (at, change, price, high, low, volume, quote_volume) in [
        (NOW, largest_change, LARGEST, LARGEST, SMALLEST, "0", "0"),
        (
            later,
            -largest_change,
            SMALLEST,
            SMALLEST,
            "0",
            LARGEST,
            LARGEST,
        ),
    ] {
        let given = MarketQuote {
            price: MarketPrice::parse(price).unwrap(),
            change_24h: MarketChange::new(change).unwrap(),
            high_24h: number(high),
            low_24h: number(low),
            volume_24h: number(volume),
            quote_volume_24h: number(quote_volume),
            ..quote(instrument, "1", at)
        };
        stored.quotes.save(&[given]).await.unwrap();

        let (read, read_at): (QuoteNumbers, OffsetDateTime) = {
            let row: (
                Decimal,
                Decimal,
                Decimal,
                Decimal,
                Decimal,
                Decimal,
                OffsetDateTime,
            ) = sqlx::query_as(
                "SELECT price, change_24h, high_24h, low_24h, volume_24h, quote_volume_24h, at \
                     FROM barras.quotes_latest",
            )
            .fetch_one(&mut stored.connect().await)
            .await
            .unwrap();
            ((row.0, row.1, row.2, row.3, row.4, row.5), row.6)
        };
        let expected = (
            given.price.decimal(),
            given.change_24h.decimal(),
            given.high_24h.decimal(),
            given.low_24h.decimal(),
            given.volume_24h.decimal(),
            given.quote_volume_24h.decimal(),
        );
        assert_eq!((read, read_at), (expected, at));
    }
}

#[tokio::test]
async fn the_figures_of_a_bar_at_their_bounds_read_back_each_in_its_column() {
    let stored = Stored::start().await;
    let instrument = stored.catalog().await[0];
    let start = datetime!(2026-12-21 05:00 UTC);
    let price = |text| MarketPrice::parse(text).unwrap();
    let figures = BarFigures {
        open: price("2"),
        high: price(LARGEST),
        low: price(SMALLEST),
        close: price("3"),
        volume: number(LARGEST),
    };
    let given = InstrumentBar {
        instrument,
        bar: Bar::new(BarInterval::Day, start, figures).unwrap(),
    };

    // Written again, as every run does, it is the same row, with its last values.
    let first = bar(instrument, BarInterval::Day, start, "5");
    stored.bars.save(&[first]).await.unwrap();
    stored.bars.save(&[given]).await.unwrap();

    let rows: Vec<(
        String,
        OffsetDateTime,
        Decimal,
        Decimal,
        Decimal,
        Decimal,
        Decimal,
    )> = sqlx::query_as(
        "SELECT interval, starts_at, open, high, low, close, volume FROM barras.market_bars",
    )
    .fetch_all(&mut stored.connect().await)
    .await
    .unwrap();
    let expected = (
        "1d".to_owned(),
        start,
        figures.open.decimal(),
        figures.high.decimal(),
        figures.low.decimal(),
        figures.close.decimal(),
        figures.volume.decimal(),
    );
    assert_eq!(rows, [expected]);
}

#[tokio::test]
async fn a_quote_that_lands_late_changes_nothing_and_one_as_old_as_the_kept_takes_its_place() {
    let stored = Stored::start().await;
    let instruments = stored.catalog().await;
    let (late, same, newer) = (instruments[0], instruments[1], instruments[2]);
    let first = [late, same, newer].map(|instrument| quote(instrument, "2", NOW));
    stored.quotes.save(&first).await.unwrap();

    let second = [
        quote(late, "3", NOW - Duration::MICROSECOND),
        quote(same, "3", NOW),
        quote(newer, "3", NOW + Duration::MICROSECOND),
    ];
    stored.quotes.save(&second).await.unwrap();

    let prices: Vec<Decimal> =
        sqlx::query_scalar("SELECT price FROM barras.quotes_latest ORDER BY instrument_id")
            .fetch_all(&mut stored.connect().await)
            .await
            .unwrap();
    assert_eq!(prices, [2, 3, 3].map(Decimal::from));
}

#[tokio::test]
async fn fifty_quotes_and_a_thousand_bars_are_each_one_write_and_none_is_none() {
    let stored = Stored::start().await;
    let instruments = stored.catalog().await;
    let quotes: Vec<MarketQuote> = instruments[..50]
        .iter()
        .map(|&instrument| quote(instrument, "2", NOW))
        .collect();
    let newest = BarInterval::Minute.newest_start(NOW);

    stored.quotes.save(&quotes).await.unwrap();
    stored.quotes.save(&[]).await.unwrap();
    let starts = up_to(BarInterval::Minute, newest, 1_000);
    stored
        .store(instruments[0], BarInterval::Minute, starts)
        .await;
    stored.bars.save(&[]).await.unwrap();

    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM barras.quotes_latest), \
                (SELECT count(*) FROM barras.market_bars)",
    )
    .fetch_one(&mut stored.connect().await)
    .await
    .unwrap();
    assert_eq!(counts, (50, 1_000));
}

#[tokio::test]
async fn a_key_given_twice_refuses_the_write_whole() {
    let stored = Stored::start().await;
    let instrument = stored.catalog().await[0];
    let quote = quote(instrument, "2", NOW);
    let bar = bar(instrument, BarInterval::Hour, NOW, "2");

    let quotes = stored.quotes.save(&[quote, quote]).await;
    let bars = stored.bars.save(&[bar, bar]).await;

    assert_eq!(quotes.unwrap_err().code(), UNAVAILABLE);
    assert_eq!(bars.unwrap_err().code(), UNAVAILABLE);
    assert_eq!(stored.coverage(instrument).await, []);
}

#[tokio::test]
async fn the_coverage_is_of_each_instrument_and_interval_that_has_bars_counted_up_to_1000() {
    let stored = Stored::start().await;
    let instruments = stored.catalog().await;
    let (many, few, none) = (instruments[0], instruments[1], instruments[2]);
    let newest = |interval: BarInterval| interval.newest_start(NOW);
    for interval in [BarInterval::Minute, BarInterval::Day] {
        // 1,001 bars, in two writes.
        let last = newest(interval);
        stored
            .store(many, interval, up_to(interval, last, 1_000))
            .await;
        let oldest = last - interval.duration() * 1_000;
        stored.store(many, interval, [oldest]).await;
    }
    let hour = BarInterval::Hour;
    stored.store(few, hour, up_to(hour, newest(hour), 7)).await;

    assert_eq!(stored.coverage(none).await, []);
    let seven = StoredBars {
        count: 7,
        oldest: newest(hour) - Duration::hours(6),
        newest: newest(hour),
    };
    assert_eq!(stored.coverage(few).await, [(hour, seven)]);
    let full = |interval: BarInterval| StoredBars {
        count: 1_000,
        oldest: newest(interval) - interval.duration() * 1_000,
        newest: newest(interval),
    };
    let expected =
        [BarInterval::Minute, BarInterval::Day].map(|interval| (interval, full(interval)));
    assert_eq!(stored.coverage(many).await, expected);
    // All at once, they are the same: three rows, and none of the instrument that has none.
    let all = stored.bars.coverage(&instruments[..3], NOW).await.unwrap();
    assert_eq!(all.len(), 3);
}

#[tokio::test]
async fn the_newest_is_the_last_bar_before_the_oldest_recent_hole_of_each_interval() {
    let stored = Stored::start().await;
    let instruments = stored.catalog().await;
    for (index, interval) in BarInterval::ALL.into_iter().enumerate() {
        let step = interval.duration();
        let newest = interval.newest_start(NOW);
        // The first start that is recent: a hole that a bar there ends is still mended.
        let edge = {
            let edge = NOW - interval.mended_for();
            let steps = (newest - edge).whole_seconds() / step.whole_seconds();
            newest - step * i32::try_from(steps).unwrap()
        };
        let [recent, old, long, two] = [0, 1, 2, 3].map(|of| instruments[index * 4 + of]);

        // Ended by the first recent bar, the hole is seen, though it lies before the window.
        let before = edge - step * 2;
        stored
            .store(recent, interval, [before - step, before])
            .await;
        stored.store(recent, interval, [edge, edge + step]).await;
        // Ended one bar earlier, it is left alone.
        let bars = [edge - step * 3, edge - step, edge, edge + step];
        stored.store(old, interval, bars).await;
        // It may have begun long before.
        let began = edge - step * 5_000;
        stored
            .store(long, interval, [began - step, began, newest])
            .await;
        // Of two, the oldest: what follows it is read again.
        let first = edge + step;
        let bars = [edge, first, first + step * 2, newest];
        stored.store(two, interval, bars).await;

        for (instrument, expected) in [
            (recent, before),
            (old, edge + step),
            (long, began),
            (two, first),
        ] {
            let coverage = stored.coverage(instrument).await;
            assert_eq!(coverage.len(), 1);
            assert_eq!(coverage[0].1.newest, expected, "{interval:?}");
        }
    }
}

// The day of Bogotá runs from 05:00 UTC to the next: the minute before it and the first of the next
// day are of neither, and a bar of another interval is no minute.
#[tokio::test]
async fn a_day_closes_at_each_instrument_s_last_minute_of_the_7_days_that_end_with_it() {
    let stored = Stored::start().await;
    let [traded, a_week_before, around] = stored.catalog().await[..3] else {
        panic!("three instruments");
    };
    let minute = BarInterval::Minute;
    let bars = [
        bar(traded, minute, datetime!(2026-12-20 12:00 UTC), "1"),
        bar(traded, minute, datetime!(2026-12-21 04:59 UTC), LARGEST),
        bar(traded, minute, datetime!(2026-12-21 05:00 UTC), "3"),
        bar(
            traded,
            BarInterval::Hour,
            datetime!(2026-12-21 04:00 UTC),
            "4",
        ),
        bar(
            a_week_before,
            minute,
            datetime!(2026-12-14 05:00 UTC),
            SMALLEST,
        ),
        bar(around, minute, datetime!(2026-12-14 04:59 UTC), "5"),
        bar(around, minute, datetime!(2026-12-21 05:00 UTC), "6"),
    ];
    stored.bars.save(&bars).await.unwrap();

    let closes = stored.bars.closes(minute, date!(2026 - 12 - 20)).await;

    let mut closes = closes.unwrap();
    closes.sort_by_key(|closed| closed.instrument);
    let expected =
        [(traded, LARGEST), (a_week_before, SMALLEST)].map(|(instrument, close)| InstrumentClose {
            instrument,
            close: MarketPrice::parse(close).unwrap(),
        });
    assert_eq!(closes, expected);
}

#[tokio::test]
async fn the_prune_deletes_one_instrument_s_bars_of_one_interval_before_the_time() {
    let stored = Stored::start().await;
    let instruments = stored.catalog().await;
    let (pruned, other) = (instruments[0], instruments[1]);
    let boundary = datetime!(2026-11-21 15:06 UTC);
    let around = [boundary - Duration::MICROSECOND, boundary];
    for (instrument, interval) in [
        (pruned, BarInterval::Minute),
        (pruned, BarInterval::Hour),
        (other, BarInterval::Minute),
    ] {
        stored.store(instrument, interval, around).await;
    }
    sqlx::query(
        "UPDATE barras.instruments SET delisted_at = listed_at + interval '1 day' WHERE id = $1",
    )
    .bind(other.as_uuid())
    .execute(&mut stored.connect().await)
    .await
    .unwrap();
    // Those that have a bar, a delisted one included.
    let with_bars = stored.bars.instruments().await.unwrap();
    assert_eq!(with_bars, [pruned, other]);

    let prune = || stored.bars.prune(pruned, BarInterval::Minute, boundary);
    assert_eq!(prune().await.unwrap(), 1);
    assert_eq!(prune().await.unwrap(), 0);

    let left: Vec<(Uuid, String, i64)> = sqlx::query_as(
        "SELECT instrument_id, interval, count(*) FROM barras.market_bars \
         GROUP BY instrument_id, interval ORDER BY instrument_id, interval DESC",
    )
    .fetch_all(&mut stored.connect().await)
    .await
    .unwrap();
    let expected = [(pruned, "1m", 1), (pruned, "1h", 2), (other, "1m", 2)]
        .map(|(id, interval, count)| (id.as_uuid(), interval.to_owned(), count));
    assert_eq!(left, expected);
}

#[tokio::test]
async fn the_tables_refuse_what_is_no_quote_and_no_bar() {
    let stored = Stored::start().await;
    let known = stored.catalog().await[0].to_string();
    let unknown = "01a295e5-e000-7000-8000-00000000f001";
    let quote = |id: &str, price: &str| {
        format!(
            "INSERT INTO barras.quotes_latest \
             (instrument_id, price, change_24h, high_24h, low_24h, volume_24h, quote_volume_24h, at) \
             VALUES ('{id}', {price}, 0, 1, 1, 1, 1, now())"
        )
    };
    let bar = |id: &str, interval: &str, figures: &str| {
        format!(
            "INSERT INTO barras.market_bars \
             (instrument_id, interval, starts_at, open, high, low, close, volume) \
             VALUES ('{id}', '{interval}', now(), {figures})"
        )
    };

    for (statement, constraint) in [
        (quote(&known, "0"), "quotes_latest_price_check"),
        (quote(unknown, "1"), "quotes_latest_instrument_id_fkey"),
        (
            bar(&known, "5m", "2, 3, 1, 2, 0"),
            "market_bars_interval_check",
        ),
        (
            bar(&known, "1m", "2, 3, 1, 2, -1"),
            "market_bars_volume_check",
        ),
        (
            bar(&known, "1m", "4, 3, 1, 2, 0"),
            "market_bars_range_check",
        ),
        (
            bar(&known, "1m", "0, 3, 1, 2, 0"),
            "market_bars_range_check",
        ),
        (
            bar(&known, "1m", "2, 3, 1, 4, 0"),
            "market_bars_range_check",
        ),
        (
            bar(&known, "1m", "2, 3, 1, 0, 0"),
            "market_bars_range_check",
        ),
        (
            bar(unknown, "1m", "2, 3, 1, 2, 0"),
            "market_bars_instrument_id_fkey",
        ),
    ] {
        let refusal = stored.refusal(&statement).await;
        assert_eq!(refusal.as_deref(), Some(constraint), "{statement}");
    }
    assert_eq!(stored.refusal(&quote(&known, "1")).await, None);
    let ends = bar(&known, "1m", "1, 3, 1, 3, 0");
    assert_eq!(stored.refusal(&ends).await, None);
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage_for_every_method() {
    let url = out_of_reach();
    let pools = pools(&url, &url);
    let (quotes, bars) = (
        MarketsQuoteRepository::new(&pools),
        MarketsBarRepository::new(&pools),
    );
    let id = InstrumentId::generate();
    let ids = [id];
    let (a_quote, a_bar) = (
        [quote(id, "2", NOW)],
        [bar(id, BarInterval::Hour, NOW, "2")],
    );

    let (saved, kept, coverage, closes, instruments, pruned) = tokio::join!(
        quotes.save(&a_quote),
        bars.save(&a_bar),
        bars.coverage(&ids, NOW),
        bars.closes(BarInterval::Minute, NOW.date()),
        bars.instruments(),
        bars.prune(id, BarInterval::Hour, NOW),
    );

    let codes = [
        saved.unwrap_err().code(),
        kept.unwrap_err().code(),
        coverage.unwrap_err().code(),
        closes.unwrap_err().code(),
        instruments.unwrap_err().code(),
        pruned.unwrap_err().code(),
    ];
    assert_eq!(codes, [UNAVAILABLE; 6]);
}
