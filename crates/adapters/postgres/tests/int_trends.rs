//! The trends in Postgres, against a real one in a container of each test's own, on the catalog the
//! migrations list: what a run ranks; the ranking replaced whole, whatever changed in it, or left
//! whole by a run that fails, and by two at once; the one of each hour, written once and pruned;
//! the list, the trend of an instrument's page, and its history by hours and by days; the plans of it all at the size of a full
//! catalog; the pool of each method; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{
    DatabaseUrl, MarketsBarRepository, MarketsMarketRepository, MarketsQuoteRepository,
    MarketsTrendRepository, Pools, migrate,
};
use barras_kernel::{AppError, InstrumentId};
use barras_markets::domain::bar::{Bar, BarFigures, InstrumentBar};
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::market_number::{MarketNumber, MarketPrice};
use barras_markets::domain::market_quote::MarketQuote;
use barras_markets::domain::symbol::Symbol;
use barras_markets::domain::trend::{
    RankedInstrument, Trend, TrendActivity, TrendListing, TrendRanking, TrendReason, current_after,
    oldest_hour_kept, surge_days,
};
use barras_markets::domain::trend_history::{TrendPoint, TrendRange};
use barras_markets::ports::{BarStore, MarketStore, QuoteStore, TrendStore};
use barras_markets::testing::sample_quote;
use barras_testkit::{PostgresContainer, closed_port};
use sqlx::{Connection, PgConnection};
use time::macros::datetime;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const NOW: OffsetDateTime = datetime!(2026-12-23 20:05 UTC);
const HOUR: OffsetDateTime = datetime!(2026-12-23 20:00 UTC);

struct Stored {
    container: PostgresContainer,
    url: DatabaseUrl,
    /// Whose read pool reaches nothing, so that every test shows that a run uses the primary.
    trends: MarketsTrendRepository,
    quotes: MarketsQuoteRepository,
    bars: MarketsBarRepository,
    /// Whose primary reaches nothing, so that every test shows what is read on the read pool.
    lists: MarketsTrendRepository,
    markets: MarketsMarketRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        let written = pools(&url, &out_of_reach());
        let read = pools(&out_of_reach(), &url);
        Self {
            trends: MarketsTrendRepository::new(&written),
            quotes: MarketsQuoteRepository::new(&written),
            bars: MarketsBarRepository::new(&written),
            lists: MarketsTrendRepository::new(&read),
            markets: MarketsMarketRepository::new(&read),
            container,
            url,
        }
    }

    /// The listed cryptos, by symbol: 40.
    async fn cryptos(&self) -> Vec<(InstrumentId, Symbol)> {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT id, symbol FROM barras.instruments WHERE class = 'crypto' ORDER BY symbol",
        )
        .fetch_all(&mut self.connect().await)
        .await
        .unwrap();
        rows.into_iter()
            .map(|(id, symbol)| (InstrumentId::from_uuid(id), Symbol::new(&symbol).unwrap()))
            .collect()
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    fn delist(&self, id: InstrumentId) {
        self.container.psql(&format!(
            "UPDATE barras.instruments SET delisted_at = listed_at + interval '1 day' \
             WHERE id = '{}'",
            id.as_uuid()
        ));
    }

    async fn list(&self) -> Vec<TrendListing> {
        self.lists.list(50).await.unwrap()
    }

    /// The instruments of the list, in its order, each with its rank.
    async fn ranks(&self) -> Vec<(InstrumentId, u32)> {
        let list = self.list().await;
        let ranks = list.iter().map(|one| (one.listing.id(), one.trend.rank));
        ranks.collect()
    }

    /// The hours kept, each with how many places its ranking has and the scores of them.
    fn hours(&self) -> String {
        self.container.psql(
            "SELECT to_char(hour AT TIME ZONE 'UTC', 'DD HH24:MI:SS'), \
                    string_agg(score::text, ' ' ORDER BY rank) \
             FROM barras.trend_history GROUP BY hour ORDER BY hour",
        )
    }
}

fn pools(primary: &DatabaseUrl, read: &DatabaseUrl) -> Pools {
    Pools::new("int_trends", primary, read, NonZeroU32::new(4).unwrap())
}

/// A URL at which no database answers.
fn out_of_reach() -> DatabaseUrl {
    let port = closed_port();
    DatabaseUrl::parse(&format!("postgres://barras:secret@127.0.0.1:{port}/barras")).unwrap()
}

fn number(text: &str) -> MarketNumber {
    MarketNumber::parse(text).unwrap()
}

fn bar(
    instrument: InstrumentId,
    interval: BarInterval,
    starts_at: OffsetDateTime,
    volume: &str,
) -> InstrumentBar {
    let price = MarketPrice::parse("5.5").unwrap();
    let figures = BarFigures {
        open: price,
        high: price,
        low: price,
        close: price,
        volume: number(volume),
    };
    InstrumentBar {
        instrument,
        bar: Bar::new(interval, starts_at, figures).unwrap(),
    }
}

/// The ranking of the instruments in the order given, each with the score and no reason.
fn ranking(
    computed_at: OffsetDateTime,
    score: u8,
    instruments: &[&(InstrumentId, Symbol)],
) -> TrendRanking {
    let items = instruments.iter().zip(1..);
    TrendRanking {
        computed_at,
        items: items
            .map(|((instrument, symbol), rank)| RankedInstrument {
                instrument: *instrument,
                symbol: symbol.clone(),
                rank,
                score,
                reasons: vec![],
            })
            .collect(),
    }
}

fn ids(instruments: &[&(InstrumentId, Symbol)]) -> Vec<InstrumentId> {
    instruments.iter().map(|(id, _)| *id).collect()
}

fn ranked(instruments: &[&(InstrumentId, Symbol)]) -> Vec<(InstrumentId, u32)> {
    ids(instruments).into_iter().zip(1..).collect()
}

#[tokio::test]
async fn a_run_reads_the_listed_instruments_quoted_after_the_time_with_their_days() {
    let stored = Stored::start().await;
    let cryptos = stored.cryptos().await;
    let [whole, dayless, old, gone] = [&cryptos[0], &cryptos[1], &cryptos[2], &cryptos[3]];
    let after = current_after(NOW);
    let mut quote = sample_quote(whole.0, 5, NOW);
    // Its two volumes differ, so that one in the place of the other shows.
    quote.volume_24h = number("12.5");
    let quotes = [
        quote,
        sample_quote(dayless.0, 5, after + Duration::SECOND),
        sample_quote(old.0, 5, after),
        sample_quote(gone.0, 5, NOW),
    ];
    stored.quotes.save(&quotes).await.unwrap();
    stored.delist(gone.0);
    let days = surge_days(NOW);
    let bars = [
        bar(whole.0, BarInterval::Day, days.start - Duration::DAY, "1"),
        bar(whole.0, BarInterval::Day, days.start, "2"),
        bar(whole.0, BarInterval::Day, days.end - Duration::DAY, "3.25"),
        bar(whole.0, BarInterval::Day, days.end, "4"),
        bar(whole.0, BarInterval::Hour, days.start, "5"),
        bar(old.0, BarInterval::Day, days.start, "6"),
    ];
    stored.bars.save(&bars).await.unwrap();

    let mut activity = stored.trends.activity(after, days).await.unwrap();

    activity.sort_by(|one, other| one.symbol.as_str().cmp(other.symbol.as_str()));
    activity[0].daily_volumes.sort();
    let expected =
        |(id, symbol): &(InstrumentId, Symbol), quote: MarketQuote, days| TrendActivity {
            instrument: *id,
            symbol: symbol.clone(),
            change_24h: quote.change_24h,
            volume_24h: quote.volume_24h,
            quote_volume_24h: quote.quote_volume_24h,
            daily_volumes: days,
        };
    assert_eq!(
        activity,
        [
            expected(whole, quotes[0], vec![number("2"), number("3.25")]),
            expected(dayless, quotes[1], vec![]),
        ]
    );
}

#[tokio::test]
async fn a_ranking_is_read_as_it_was_kept_with_the_prices_and_without_the_delisted() {
    let stored = Stored::start().await;
    let cryptos = stored.cryptos().await;
    let [first, second, gone, last] = [&cryptos[7], &cryptos[2], &cryptos[5], &cryptos[4]];
    let mut given = ranking(NOW, 0, &[first, second, gone, last]);
    given.items[0].score = 100;
    given.items[0].reasons = TrendReason::ALL.to_vec();
    given.items[1].score = 87;
    given.items[1].reasons = vec![TrendReason::InTheNews];
    assert_eq!(stored.trends.replace(&given).await.unwrap(), []);
    let quote = sample_quote(first.0, 5, NOW);
    stored.quotes.save(&[quote]).await.unwrap();
    let hours = (0..30).map(|back| {
        let start = HOUR - Duration::hours(back);
        bar(first.0, BarInterval::Hour, start, "1")
    });
    stored.bars.save(&hours.collect::<Vec<_>>()).await.unwrap();
    stored.delist(gone.0);

    let list = stored.list().await;

    let trend = |place: usize| Trend {
        rank: given.items[place].rank,
        score: given.items[place].score,
        reasons: given.items[place].reasons.clone(),
        computed_at: NOW,
    };
    let read: Vec<_> = list
        .iter()
        .map(|one| (one.listing.id(), one.trend.clone()))
        .collect();
    assert_eq!(
        read,
        [
            (first.0, trend(0)),
            (second.0, trend(1)),
            (last.0, trend(3))
        ]
    );
    let prices = |one: &TrendListing| (one.listing.market.quote, one.listing.sparkline.len());
    assert_eq!(prices(&list[0]), (Some(quote), 24));
    assert_eq!(prices(&list[1]), (None, 0));
    assert_eq!(stored.lists.list(2).await.unwrap(), list[..2]);

    // The page of each shows the same trend, and none for one delisted or never ranked.
    let page = |id| stored_page(&stored.markets, id);
    assert_eq!(page(first.0).await, Some(trend(0)));
    assert_eq!(page(last.0).await, Some(trend(3)));
    assert_eq!(page(gone.0).await, None);
    assert_eq!(page(cryptos[9].0).await, None);
}

async fn stored_page(markets: &MarketsMarketRepository, id: InstrumentId) -> Option<Trend> {
    let page = markets.one(id).await.unwrap().unwrap();
    assert_eq!(page.market.instrument.id, id);
    page.trend
}

#[tokio::test]
async fn a_ranking_takes_the_place_of_the_last_and_answers_its_top() {
    let stored = Stored::start().await;
    let cryptos = stored.cryptos().await;
    let cryptos: Vec<_> = cryptos.iter().collect();
    let ten = &cryptos[..10];
    let replace = |instruments: Vec<_>| {
        let given = ranking(NOW, 50, &instruments);
        let trends = &stored.trends;
        async move { trends.replace(&given).await.unwrap() }
    };

    assert_eq!(replace(ten.to_vec()).await, []);
    assert_eq!(stored.ranks().await, ranked(ten));

    // The first two change places: an update would break the key of the ranks.
    let mut swapped = ten.to_vec();
    swapped.swap(0, 1);
    assert_eq!(replace(swapped.clone()).await, ids(&ten[..8]));
    assert_eq!(stored.ranks().await, ranked(&swapped));

    // The first drops out, and one that was not there comes in.
    let mut others = swapped[1..].to_vec();
    others.push(cryptos[10]);
    assert_eq!(replace(others.clone()).await, ids(&swapped[..8]));
    assert_eq!(stored.ranks().await, ranked(&others));

    // The same twice, then nothing to rank.
    assert_eq!(replace(others.clone()).await, ids(&others[..8]));
    assert_eq!(stored.ranks().await, ranked(&others));
    assert_eq!(replace(vec![]).await, ids(&others[..8]));
    assert_eq!(stored.ranks().await, []);
    assert_eq!(replace(vec![]).await, []);
}

#[tokio::test]
async fn a_ranking_that_cannot_be_kept_leaves_the_last_one_whole() {
    let stored = Stored::start().await;
    let cryptos = stored.cryptos().await;
    let kept = [&cryptos[0], &cryptos[1]];
    stored
        .trends
        .replace(&ranking(NOW, 50, &kept))
        .await
        .unwrap();
    let unknown = (InstrumentId::generate(), cryptos[2].1.clone());

    let later = ranking(NOW + Duration::HOUR, 60, &[&cryptos[1], &unknown]);
    let error = stored.trends.replace(&later).await.unwrap_err();

    assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
    assert_eq!(stored.ranks().await, ranked(&kept));
    assert_eq!(stored.hours(), "23 20:00:00|50 50");
}

#[tokio::test]
async fn two_rankings_at_once_leave_the_whole_of_one() {
    let stored = Stored::start().await;
    let cryptos = stored.cryptos().await;
    let cryptos: Vec<_> = cryptos.iter().collect();
    let (one, other) = (&cryptos[..20], &cryptos[10..40]);
    let mut last = vec![];
    // From an empty table and from a full one.
    for _ in 0..10 {
        let (given, against) = (ranking(NOW, 50, one), ranking(NOW, 60, other));
        let (first, second) = tokio::join!(
            stored.trends.replace(&given),
            stored.trends.replace(&against)
        );
        let (first, second) = (first.unwrap(), second.unwrap());

        // One replaced what was there, and the other what the first left.
        let ranks = stored.ranks().await;
        if ranks == ranked(other) {
            assert_eq!((first, second), (last, ids(&one[..8])));
            last = ids(&other[..8]);
        } else {
            assert_eq!(ranks, ranked(one));
            assert_eq!((second, first), (last, ids(&other[..8])));
            last = ids(&one[..8]);
        }
    }
    assert_eq!(stored.hours().lines().count(), 1);
}

#[tokio::test]
async fn an_hour_keeps_its_first_ranking_alone_until_it_is_pruned() {
    let stored = Stored::start().await;
    let cryptos = stored.cryptos().await;
    let [one, other] = [&cryptos[0], &cryptos[1]];
    let late = datetime!(2026-12-23 20:59:59.999 UTC);
    let next = datetime!(2026-12-23 21:00 UTC);
    for given in [
        // A run with nothing to rank writes no hour, so the next one does.
        ranking(HOUR, 0, &[]),
        ranking(NOW, 50, &[one]),
        ranking(late, 60, &[other, one]),
        ranking(next, 70, &[other, one]),
        ranking(next, 70, &[other, one]),
    ] {
        stored.trends.replace(&given).await.unwrap();
    }
    assert_eq!(stored.hours(), "23 20:00:00|50\n23 21:00:00|70 70");

    assert_eq!(stored.trends.prune_history(HOUR).await.unwrap(), 0);
    assert_eq!(stored.trends.prune_history(next).await.unwrap(), 1);
    assert_eq!(stored.hours(), "23 21:00:00|70 70");
}

#[tokio::test]
async fn a_history_has_the_hours_of_its_span_and_a_day_of_bogota_its_best_place_and_top_score() {
    let stored = Stored::start().await;
    let cryptos = stored.cryptos().await;
    let [one, other] = [&cryptos[0], &cryptos[1]];
    // 04:00 UTC is the last hour of the 22nd in Bogotá, and 05:00 the first of the 23rd.
    stored.container.psql(&format!(
        "INSERT INTO barras.trend_history (instrument_id, hour, score, rank) VALUES \
             ('{0}', '2026-12-22 03:00+00', 90, 2), ('{0}', '2026-12-23 04:00+00', 40, 7), \
             ('{0}', '2026-12-23 05:00+00', 99, 3), ('{0}', '2026-12-23 07:00+00', 70, 2), \
             ('{0}', '2026-12-23 08:00+00', 80, 2), ('{0}', '2026-12-23 09:00+00', 75, 2), \
             ('{1}', '2026-12-23 08:00+00', 100, 1)",
        one.0.as_uuid(),
        other.0.as_uuid(),
    ));
    stored.delist(one.0);
    let point = |starts_at, rank, score| TrendPoint {
        starts_at,
        rank,
        score,
    };
    let history = async |id, interval, starts| {
        let read = stored.lists.history(id, interval, starts).await;
        read.unwrap()
    };

    let from = datetime!(2026-12-23 04:00 UTC);
    let until = datetime!(2026-12-23 08:00 UTC);
    assert_eq!(
        history(one.0, BarInterval::Hour, from..until).await,
        Some(vec![
            point(from, 7, 40),
            point(datetime!(2026-12-23 05:00 UTC), 3, 99),
            point(datetime!(2026-12-23 07:00 UTC), 2, 70),
        ])
    );
    let days = datetime!(2026-12-21 05:00 UTC)..datetime!(2026-12-24 05:00 UTC);
    assert_eq!(
        history(one.0, BarInterval::Day, days.clone()).await,
        Some(vec![
            point(datetime!(2026-12-21 05:00 UTC), 2, 90),
            point(datetime!(2026-12-22 05:00 UTC), 7, 40),
            point(datetime!(2026-12-23 05:00 UTC), 2, 80),
        ])
    );
    let never = cryptos[2].0;
    assert_eq!(
        history(never, BarInterval::Day, days.clone()).await,
        Some(vec![])
    );
    let unknown = InstrumentId::generate();
    assert_eq!(history(unknown, BarInterval::Day, days).await, None);
}

/// What the statements read of the two tables that grow.
struct Reads {
    /// How many times each table was read whole.
    whole: Vec<(String, i64)>,
    /// How many pages were read of the history's index, all of which a scan of the whole index reads,
    /// and `whole` does not count. Its `idx_tup_read` would not tell: it counts the entries a scan
    /// answers, not those it passes over.
    history_pages: i64,
}

/// What was read, once the pools closed: when a session ends, Postgres has counted all it did.
async fn reads(stored: &Stored, pools: &Pools) -> Reads {
    pools.close().await;
    let mut watcher = stored.connect().await;
    let mut sessions = 0_i64;
    for _ in 0..500 {
        sessions =
            sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE application_name = $1")
                .bind(AT_FULL_SIZE)
                .fetch_one(&mut watcher)
                .await
                .unwrap();
        if sessions == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(sessions, 0, "the sessions that did not end");
    let whole = sqlx::query_as(
        "SELECT relname::text, seq_scan FROM pg_stat_user_tables \
         WHERE relname IN ('market_bars', 'trend_history') ORDER BY relname",
    );
    let history_pages = sqlx::query_scalar(
        "SELECT sum(idx_blks_read + idx_blks_hit)::int8 FROM pg_statio_user_indexes \
         WHERE relname = 'trend_history'",
    );
    Reads {
        whole: whole.fetch_all(&mut watcher).await.unwrap(),
        history_pages: history_pages.fetch_one(&mut watcher).await.unwrap(),
    }
}

/// The name of the sessions of the pools whose reads are counted.
const AT_FULL_SIZE: &str = "int_trends_at_full_size";

fn counted_pools(url: &DatabaseUrl) -> Pools {
    Pools::new(AT_FULL_SIZE, url, url, NonZeroU32::new(2).unwrap())
}

// The bars and the history are the tables that grow; the others hold a row an instrument.
#[tokio::test]
async fn at_a_full_catalog_no_statement_reads_the_bars_or_the_history_whole() {
    let stored = Stored::start().await;
    let cryptos = stored.cryptos().await;
    let quotes: Vec<_> = cryptos
        .iter()
        .map(|(id, _)| sample_quote(*id, 5, NOW))
        .collect();
    stored.quotes.save(&quotes).await.unwrap();
    // 2,000 minutes, 2,000 hours and 5,500 days, the 15 years there are, of each crypto, and the 400 days of the history.
    stored.container.psql(
        "INSERT INTO barras.market_bars \
             (instrument_id, interval, starts_at, open, high, low, close, volume) \
         SELECT instrument.id, span.interval, span.last - span.step * back, 1, 1, 1, 1, 1 \
         FROM barras.instruments AS instrument \
         CROSS JOIN (VALUES ('1m', interval '1 minute', 2000, timestamptz '2026-12-23 20:04+00'), \
                            ('1h', interval '1 hour', 2000, '2026-12-23 20:00+00'), \
                            ('1d', interval '1 day', 5500, '2026-12-23 05:00+00')) \
              AS span (interval, step, bars, last) \
         CROSS JOIN generate_series(0, span.bars - 1) AS back \
         WHERE instrument.class = 'crypto'; \
         INSERT INTO barras.trend_history (instrument_id, hour, score, rank) \
         SELECT id, timestamptz '2026-12-23 19:00+00' - interval '1 hour' * back, 50, \
                row_number() OVER (PARTITION BY back ORDER BY id) \
         FROM barras.instruments CROSS JOIN generate_series(0, 9599) AS back \
         WHERE class = 'crypto'; \
         ANALYZE",
    );
    let before = reads(&stored, &counted_pools(&stored.url)).await;
    let pools = counted_pools(&stored.url);
    let trends = MarketsTrendRepository::new(&pools);

    let all: Vec<_> = cryptos.iter().collect();
    let run = trends
        .activity(current_after(NOW), surge_days(NOW))
        .await
        .unwrap();
    assert_eq!(run.len(), 40);
    assert!(run.iter().all(|one| one.daily_volumes.len() == 30));
    for minute in 0..2 {
        let given = ranking(NOW + Duration::minutes(minute), 50, &all);
        trends.replace(&given).await.unwrap();
    }
    assert_eq!(trends.list(50).await.unwrap().len(), 40);
    assert!(
        stored_page(&MarketsMarketRepository::new(&pools), all[0].0)
            .await
            .is_some()
    );
    // A year of days is an instrument's part of the history, some 9,000 of its 384,000 rows.
    for (range, points) in [(TrendRange::Month, 720), (TrendRange::Year, 366)] {
        let (interval, starts) = range.points(NOW);
        let asked = std::time::Instant::now();
        let history = trends.history(all[1].0, interval, starts).await;
        println!("{range:?} of the trends in {:?}", asked.elapsed());
        assert_eq!(history.unwrap().unwrap().len(), points);
    }
    // The largest chart: every day of Bitcoin's 15 years, by weeks. ADR-0014 gives a read 150 ms.
    let charts = MarketsBarRepository::new(&pools);
    let daily_from = datetime!(2024-03-29 05:00 UTC);
    let mut fastest = std::time::Duration::MAX;
    for _ in 0..5 {
        let asked = std::time::Instant::now();
        let chart = charts.whole_series(all[0].0, daily_from).await;
        fastest = fastest.min(asked.elapsed());
        assert_eq!(chart.unwrap().unwrap().bars.len(), 787);
    }
    println!("5,500 days by weeks in {fastest:?}");
    assert!(
        fastest < std::time::Duration::from_millis(150),
        "{fastest:?}"
    );
    // The day's prune, a day after the last.
    let oldest = oldest_hour_kept(NOW) + Duration::DAY;
    assert_eq!(trends.prune_history(oldest).await.unwrap(), 24 * 40);

    let after = reads(&stored, &pools).await;
    assert_eq!(after.whole, before.whole);
    let pages = after.history_pages - before.history_pages;
    // Some 400, most of them the prune's; the whole index is some 3,400.
    assert!(pages < 1_000, "{pages} pages of the history's index");
}

#[tokio::test]
async fn every_method_answers_unavailable_when_its_pool_is_out_of_reach() {
    let store = MarketsTrendRepository::new(&pools(&out_of_reach(), &out_of_reach()));
    let empty = ranking(NOW, 0, &[]);

    let (activity, replaced, list, history, pruned) = tokio::join!(
        store.activity(NOW, surge_days(NOW)),
        store.replace(&empty),
        store.list(50),
        store.history(InstrumentId::generate(), BarInterval::Hour, HOUR..NOW),
        store.prune_history(NOW),
    );

    let codes = [
        activity.unwrap_err().code(),
        replaced.unwrap_err().code(),
        list.unwrap_err().code(),
        history.unwrap_err().code(),
        pruned.unwrap_err().code(),
    ];
    assert_eq!(codes, ["MARKETS_UNAVAILABLE"; 5]);
}
