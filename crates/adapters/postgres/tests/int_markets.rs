//! What Mercados reads in Postgres, against a real one in a container of each test's own, on the
//! catalog the migrations list: a page of instruments with their quotes and the closes of their
//! last 24 hours, page after page; the most traded cryptos; one instrument, delisted or not; its
//! bars over a time, and all of its days, by weeks once they are many; the aliases of the catalog; the prices capital values a holding with; the pool of every method; and every
//! failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{
    DatabaseUrl, MarketsBarRepository, MarketsInstrumentRepository, MarketsMarketRepository,
    MarketsQuoteRepository, Pools, migrate,
};
use barras_kernel::{AppError, Currency, InstrumentId, PageLimit};
use barras_markets::domain::alias::InstrumentAlias;
use barras_markets::domain::bar::{
    Bar, BarFigures, DayClose, InstrumentBar, SeriesBar, SeriesInterval,
};
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::instrument::InstrumentFilter;
use barras_markets::domain::instrument_class::InstrumentClass;
use barras_markets::domain::market_change::MarketChange;
use barras_markets::domain::market_listing::MarketListing;
use barras_markets::domain::market_number::{MarketNumber, MarketPrice};
use barras_markets::domain::market_quote::{InstrumentPrices, MarketQuote, PriceInForce};
use barras_markets::domain::search_text::SearchText;
use barras_markets::ports::{BarStore, InstrumentStore, MarketStore, QuoteStore};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::macros::{date, datetime};
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

const NOW: OffsetDateTime = datetime!(2026-12-22 15:07 UTC);
const HOUR: OffsetDateTime = datetime!(2026-12-22 15:00 UTC);

struct Stored {
    container: PostgresContainer,
    markets: MarketsMarketRepository,
    quotes: MarketsQuoteRepository,
    bars: MarketsBarRepository,
    charts: MarketsBarRepository,
    prices: MarketsQuoteRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        // The primary reaches nothing for Mercados, so every test shows that it reads on the read
        // pool.
        let written = pools(&url, &out_of_reach());
        let read = pools(&out_of_reach(), &url);
        Self {
            markets: MarketsMarketRepository::new(&read),
            charts: MarketsBarRepository::new(&read),
            prices: MarketsQuoteRepository::new(&read),
            quotes: MarketsQuoteRepository::new(&written),
            bars: MarketsBarRepository::new(&written),
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    async fn id_of(&self, symbol: &str) -> InstrumentId {
        let id: Uuid = sqlx::query_scalar("SELECT id FROM barras.instruments WHERE symbol = $1")
            .bind(symbol)
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap();
        InstrumentId::from_uuid(id)
    }

    /// The listed instruments, in the order the database gives names and ids.
    async fn in_order(&self) -> Vec<InstrumentId> {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM barras.instruments WHERE delisted_at IS NULL ORDER BY name, id",
        )
        .fetch_all(&mut self.connect().await)
        .await
        .unwrap();
        ids.into_iter().map(InstrumentId::from_uuid).collect()
    }

    /// Delists the instrument a day after it was listed, and answers when that was.
    async fn delist(&self, id: InstrumentId) -> OffsetDateTime {
        sqlx::query_scalar(
            "UPDATE barras.instruments SET delisted_at = listed_at + interval '1 day' \
             WHERE id = $1 RETURNING delisted_at",
        )
        .bind(id.as_uuid())
        .fetch_one(&mut self.connect().await)
        .await
        .unwrap()
    }

    /// Stores a bar of the interval for each close, the last at `last`.
    async fn store(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        last: OffsetDateTime,
        closes: &[&str],
    ) {
        let start = |place: usize| {
            let back = u32::try_from(closes.len() - 1 - place).unwrap();
            last - interval.duration() * back
        };
        let bars: Vec<_> = closes
            .iter()
            .enumerate()
            .map(|(place, close)| bar(instrument, interval, start(place), close))
            .collect();
        self.bars.save(&bars).await.unwrap();
    }

    /// The listing of one listed instrument, found by its symbol.
    async fn listing(&self, symbol: &str) -> MarketListing {
        let filter = InstrumentFilter {
            class: None,
            text: Some(SearchText::new(symbol).unwrap()),
        };
        let page = self.markets.page(&filter, None, limit(50)).await.unwrap();
        let [listing] = page.items.try_into().unwrap();
        listing
    }
}

fn pools(primary: &DatabaseUrl, read: &DatabaseUrl) -> Pools {
    Pools::new("barras-api", primary, read, NonZeroU32::new(4).unwrap())
}

/// A URL at which no database answers.
fn out_of_reach() -> DatabaseUrl {
    let port = closed_port();
    DatabaseUrl::parse(&format!("postgres://barras:secret@127.0.0.1:{port}/barras")).unwrap()
}

fn limit(value: u32) -> PageLimit {
    PageLimit::new(value).unwrap()
}

fn number(text: &str) -> MarketNumber {
    MarketNumber::parse(text).unwrap()
}

fn bar(
    instrument: InstrumentId,
    interval: BarInterval,
    starts_at: OffsetDateTime,
    close: &str,
) -> InstrumentBar {
    let price = |text| MarketPrice::parse(text).unwrap();
    let figures = BarFigures {
        open: price("1"),
        high: price("100000"),
        low: price("0.1"),
        close: price(close),
        volume: number("2"),
    };
    InstrumentBar {
        instrument,
        bar: Bar::new(interval, starts_at, figures).unwrap(),
    }
}

/// A quote whose six numbers differ, so that a column in the place of another shows.
fn quote(instrument: InstrumentId, quote_volume: &str, at: OffsetDateTime) -> MarketQuote {
    MarketQuote {
        instrument,
        price: MarketPrice::parse("88250.5").unwrap(),
        change_24h: MarketChange::new(Decimal::new(-150, 2)).unwrap(),
        high_24h: number("89900"),
        low_24h: number("87010.25"),
        volume_24h: number("1204.55"),
        quote_volume_24h: number(quote_volume),
        at,
    }
}

fn closes(listing: &MarketListing) -> Vec<String> {
    let closes = listing.sparkline.iter();
    closes.map(|close| close.decimal().to_string()).collect()
}

fn ids(listings: &[MarketListing]) -> Vec<InstrumentId> {
    listings.iter().map(MarketListing::id).collect()
}

// Popular compares the volumes as they stand (BAR-36 plan R2). The migration that lists a crypto
// in another currency fails here, and brings the conversion.
#[tokio::test]
async fn every_listed_crypto_is_priced_in_dollars() {
    let stored = Stored::start().await;
    let cryptos = InstrumentFilter {
        class: Some(InstrumentClass::Crypto),
        text: None,
    };
    let page = stored
        .markets
        .page(&cryptos, None, limit(50))
        .await
        .unwrap();
    assert_eq!((page.items.len(), page.next), (40, None));
    for listing in page.items {
        let instrument = listing.market.instrument;
        assert_eq!(
            instrument.currency,
            Currency::USD,
            "{}",
            instrument.symbol.as_str()
        );
    }
}

#[tokio::test]
async fn a_listing_has_its_quote_and_the_closes_of_its_last_24_hours_oldest_first() {
    let stored = Stored::start().await;
    let (bitcoin, ether) = (stored.id_of("BTC-USD").await, stored.id_of("ETH-USD").await);
    let old = quote(bitcoin, "500", NOW - Duration::days(30));
    stored.quotes.save(&[old]).await.unwrap();
    let hours: Vec<String> = (1..=30).map(|hour| format!("{hour}.5")).collect();
    let hours: Vec<&str> = hours.iter().map(String::as_str).collect();
    stored.store(bitcoin, BarInterval::Hour, HOUR, &hours).await;
    // Neither a minute, a day nor another instrument's hour is a close of the sparkline.
    stored
        .store(bitcoin, BarInterval::Minute, NOW, &["77", "78"])
        .await;
    let midnight = datetime!(2026-12-22 5:00 UTC);
    stored
        .store(bitcoin, BarInterval::Day, midnight, &["79"])
        .await;
    stored
        .store(ether, BarInterval::Hour, HOUR, &["2", "0.10"])
        .await;

    let listing = stored.listing("BTC-USD").await;
    assert_eq!(listing.market.instrument.id, bitcoin);
    assert_eq!(listing.market.quote, Some(old));
    assert_eq!(listing.market.source.as_deref(), Some("bitstamp"));
    assert_eq!(listing.market.delisted_at, None);
    assert_eq!(closes(&listing), hours[6..]);

    let listing = stored.listing("ETH-USD").await;
    assert_eq!(
        (listing.market.quote, closes(&listing)),
        (None, vec!["2".to_owned(), "0.1".to_owned()])
    );

    let listing = stored.listing("PFCIBEST").await;
    assert_eq!((listing.market.quote, closes(&listing)), (None, vec![]));
    assert_eq!(listing.market.source, None);
}

#[tokio::test]
async fn the_pages_visit_every_listed_instrument_once_and_go_on_after_a_delisted_one() {
    let stored = Stored::start().await;
    let every = InstrumentFilter::default();
    let in_order = stored.in_order().await;

    let first = stored.markets.page(&every, None, limit(50)).await.unwrap();
    assert_eq!(ids(&first.items), in_order[..50]);
    let next = InstrumentId::parse(first.next.unwrap().as_str()).unwrap();
    assert_eq!(next, in_order[49]);
    stored.delist(next).await;
    let last = stored
        .markets
        .page(&every, Some(next), limit(50))
        .await
        .unwrap();
    assert_eq!(
        (ids(&last.items), last.next),
        (in_order[50..].to_vec(), None)
    );

    let first = stored.markets.page(&every, None, limit(50)).await.unwrap();
    assert!(!ids(&first.items).contains(&next));
    let unknown = Some(InstrumentId::generate());
    let none = stored
        .markets
        .page(&every, unknown, limit(50))
        .await
        .unwrap();
    assert_eq!((none.items, none.next), (vec![], None));
}

#[tokio::test]
async fn the_popular_are_the_listed_cryptos_of_most_volume_quoted_after_the_time() {
    let stored = Stored::start().await;
    let [ada, bitcoin, dot, ether, sol] = [
        stored.id_of("ADA-USD").await,
        stored.id_of("BTC-USD").await,
        stored.id_of("DOT-USD").await,
        stored.id_of("ETH-USD").await,
        stored.id_of("SOL-USD").await,
    ];
    let stock = stored.id_of("PFCIBEST").await;
    let after = NOW - Duration::days(7);
    let quotes = [
        // Past 9, so that volumes compared as texts would come out of order.
        quote(ether, "9", NOW),
        quote(bitcoin, "10", after + Duration::SECOND),
        quote(sol, "9", NOW),
        quote(ada, "99", after),
        quote(dot, "98", NOW),
        quote(stock, "97", NOW),
    ];
    stored.quotes.save(&quotes).await.unwrap();
    stored.delist(dot).await;
    stored
        .store(bitcoin, BarInterval::Hour, HOUR, &["3", "4"])
        .await;

    let popular = stored.markets.popular(after, 10).await.unwrap();
    let mut of_nine = [ether, sol];
    of_nine.sort();
    assert_eq!(ids(&popular), [bitcoin, of_nine[0], of_nine[1]]);
    assert_eq!(popular[0].market.quote, Some(quotes[1]));
    assert_eq!(closes(&popular[0]), ["3", "4"]);
    assert_eq!(closes(&popular[1]), Vec::<String>::new());

    let first = stored.markets.popular(after, 1).await.unwrap();
    assert_eq!(ids(&first), [bitcoin]);
}

#[tokio::test]
async fn one_instrument_is_read_listed_or_delisted_and_an_id_of_none_is_none() {
    let stored = Stored::start().await;
    let (bitcoin, stock) = (
        stored.id_of("BTC-USD").await,
        stored.id_of("PFCIBEST").await,
    );
    let its_quote = quote(bitcoin, "500", NOW);
    stored.quotes.save(&[its_quote]).await.unwrap();
    let delisted_at = stored.delist(bitcoin).await;

    let gone = stored.markets.one(bitcoin).await.unwrap().unwrap().market;
    assert_eq!(gone.instrument.symbol.as_str(), "BTC-USD");
    assert_eq!(gone.delisted_at, Some(delisted_at));
    assert_eq!(gone.quote, Some(its_quote));

    let share = stored.markets.one(stock).await.unwrap().unwrap().market;
    assert_eq!(
        (share.instrument.id, share.delisted_at, share.quote),
        (stock, None, None)
    );

    let none = stored.markets.one(InstrumentId::generate()).await.unwrap();
    assert_eq!(none, None);
}

#[tokio::test]
async fn a_series_holds_the_bars_of_its_interval_that_start_in_the_span_oldest_first() {
    let stored = Stored::start().await;
    let (bitcoin, stock) = (
        stored.id_of("BTC-USD").await,
        stored.id_of("PFCIBEST").await,
    );
    stored
        .store(bitcoin, BarInterval::Hour, HOUR, &["5", "6.10", "7", "4"])
        .await;
    stored
        .store(bitcoin, BarInterval::Minute, HOUR, &["8"])
        .await;
    let ether = stored.id_of("ETH-USD").await;
    stored.store(ether, BarInterval::Hour, HOUR, &["9"]).await;
    stored.delist(bitcoin).await;
    let starts = HOUR - Duration::hours(2)..HOUR;

    let series = stored
        .charts
        .series(bitcoin, BarInterval::Hour, starts.clone());
    let series = series.await.unwrap().unwrap();
    assert_eq!(
        (series.currency, series.interval),
        (Currency::USD, SeriesInterval::Kept(BarInterval::Hour))
    );
    let expected = [
        bar(bitcoin, BarInterval::Hour, starts.start, "6.1").bar,
        bar(
            bitcoin,
            BarInterval::Hour,
            starts.start + Duration::HOUR,
            "7",
        )
        .bar,
    ];
    assert_eq!(series.bars, expected.map(SeriesBar::from));

    let empty = stored
        .charts
        .series(stock, BarInterval::Hour, starts.clone())
        .await;
    let empty = empty.unwrap().unwrap();
    assert_eq!((empty.currency, empty.bars), (Currency::COP, vec![]));

    let unknown = InstrumentId::generate();
    let none = stored
        .charts
        .series(unknown, BarInterval::Hour, starts)
        .await;
    assert_eq!(none.unwrap(), None);
}

/// A day with its open, high, low, close and volume.
fn day(instrument: InstrumentId, starts_at: OffsetDateTime, figures: [&str; 5]) -> InstrumentBar {
    let [open, high, low, close] = [0, 1, 2, 3].map(|at| MarketPrice::parse(figures[at]).unwrap());
    let figures = BarFigures {
        open,
        high,
        low,
        close,
        volume: number(figures[4]),
    };
    InstrumentBar {
        instrument,
        bar: Bar::new(BarInterval::Day, starts_at, figures).unwrap(),
    }
}

#[tokio::test]
async fn every_day_is_a_bar_until_the_oldest_is_too_old_and_then_a_bogota_week_is() {
    let stored = Stored::start().await;
    let [bitcoin, ether] = [stored.id_of("BTC-USD").await, stored.id_of("ETH-USD").await];
    // A Sunday, the Monday after it, its Wednesday, and the Monday of the week after the next: a
    // day of Bogotá starts at 05:00 UTC, so the Sunday's last hours are a Monday in UTC.
    let sunday = datetime!(2026-12-06 05:00 UTC);
    let days = [
        day(bitcoin, sunday, ["9", "9.5", "8", "8.5", "1"]),
        day(
            bitcoin,
            sunday + Duration::DAY,
            ["5", "6", "4", "5.5", "1.5"],
        ),
        day(
            bitcoin,
            sunday + Duration::days(3),
            ["7", "10", "3", "4", "0.25"],
        ),
        day(
            bitcoin,
            sunday + Duration::days(15),
            ["2", "2", "2", "2", "0"],
        ),
    ];
    stored.bars.save(&days).await.unwrap();
    stored
        .bars
        .save(&[
            day(ether, sunday, ["1", "1", "1", "1", "1"]),
            bar(bitcoin, BarInterval::Hour, sunday, "77"),
        ])
        .await
        .unwrap();
    let whole = async |id, from| stored.charts.whole_series(id, from).await.unwrap();

    let daily = whole(bitcoin, sunday).await.unwrap();
    assert_eq!(
        (daily.currency, daily.interval),
        (Currency::USD, SeriesInterval::Kept(BarInterval::Day))
    );
    assert_eq!(daily.bars, days.map(|day| SeriesBar::from(day.bar)));

    let weekly = whole(bitcoin, sunday + Duration::SECOND).await.unwrap();
    assert_eq!(weekly.interval, SeriesInterval::Week);
    let week = |starts_at, figures| SeriesBar::from(day(bitcoin, starts_at, figures).bar);
    let expected = [
        week(sunday - Duration::days(6), ["9", "9.5", "8", "8.5", "1"]),
        week(sunday + Duration::DAY, ["5", "10", "3", "4", "1.75"]),
        week(sunday + Duration::days(15), ["2", "2", "2", "2", "0"]),
    ];
    assert_eq!(weekly.bars, expected);

    let stock = stored.id_of("PFCIBEST").await;
    let empty = whole(stock, sunday).await.unwrap();
    assert_eq!(
        (empty.currency, empty.interval, empty.bars),
        (
            Currency::COP,
            SeriesInterval::Kept(BarInterval::Day),
            vec![]
        )
    );
    assert_eq!(whole(InstrumentId::generate(), sunday).await, None);
}

/// The baseline days of Home on the day of `NOW`.
const BASELINES: [Date; 3] = [
    date!(2026 - 12 - 21),
    date!(2026 - 12 - 15),
    date!(2026 - 11 - 22),
];

fn close(day: Date, price: &str) -> DayClose {
    DayClose {
        day,
        close: MarketPrice::parse(price).unwrap(),
    }
}

/// The prices of the instruments over the days, in the order of the instruments asked for.
async fn prices_of(
    stored: &Stored,
    instruments: &[InstrumentId],
    days: &[Date],
) -> Vec<InstrumentPrices> {
    let after = MarketQuote::in_force_after(NOW);
    let prices = stored.prices.prices(instruments, days, after).await;
    let mut prices = prices.unwrap();
    prices.sort_by_key(|read| instruments.iter().position(|id| *id == read.instrument));
    let closes = prices.iter_mut().map(|read| &mut read.closes);
    closes.for_each(|closes| closes.sort_by_key(|close| std::cmp::Reverse(close.day)));
    prices
}

// A day of Bogotá starts at 05:00 UTC: the bar of 04:00 is the last of the day before, and the bar
// of 05:00 the first of its own.
#[tokio::test]
async fn a_price_comes_with_the_close_of_the_last_hour_of_each_day_in_bogota() {
    let stored = Stored::start().await;
    let bitcoin = stored.id_of("BTC-USD").await;
    let ether = stored.id_of("ETH-USD").await;
    let edge = datetime!(2026-12-22 05:00 UTC);
    for (instrument, interval, last, closes) in [
        // 03:00, 04:00 and 05:00: the second closes the 21st, and the third opens the 22nd.
        (bitcoin, BarInterval::Hour, edge, &["11", "12", "13"][..]),
        // The first hour of the 15th is all that day has; the one before it is the 14th's.
        (
            bitcoin,
            BarInterval::Hour,
            datetime!(2026-12-15 05:00 UTC),
            &["14", "15"],
        ),
        // Later than the last hour of the 21st, but no hourly bar.
        (
            bitcoin,
            BarInterval::Minute,
            edge - Duration::MINUTE,
            &["16"],
        ),
        (bitcoin, BarInterval::Day, edge - Duration::DAY, &["17"]),
        (ether, BarInterval::Hour, edge - Duration::HOUR, &["18"]),
        // The 15th has none of its own: it closes at the last of the 7 days that end with it.
        (
            ether,
            BarInterval::Hour,
            datetime!(2026-12-09 05:00 UTC),
            &["19", "20"],
        ),
    ] {
        stored.store(instrument, interval, last, closes).await;
    }
    stored
        .quotes
        .save(&[quote(bitcoin, "5", NOW)])
        .await
        .unwrap();

    let prices = prices_of(&stored, &[ether, bitcoin], &BASELINES).await;

    let in_force = PriceInForce {
        price: MarketPrice::parse("88250.5").unwrap(),
        at: NOW,
    };
    let expected = [
        InstrumentPrices {
            instrument: ether,
            source: Some("bitstamp".to_owned()),
            in_force: None,
            closes: vec![close(BASELINES[0], "18"), close(BASELINES[1], "20")],
        },
        InstrumentPrices {
            instrument: bitcoin,
            source: Some("bitstamp".to_owned()),
            in_force: Some(in_force),
            closes: vec![close(BASELINES[0], "12"), close(BASELINES[1], "15")],
        },
    ];
    assert_eq!(prices, expected);
}

#[tokio::test]
async fn an_instrument_without_bars_or_a_quote_in_force_and_no_days_still_have_their_answer() {
    let stored = Stored::start().await;
    let [last, expired, unquoted] = [
        stored.id_of("BTC-USD").await,
        stored.id_of("ETH-USD").await,
        stored.id_of("PFCIBEST").await,
    ];
    let week_ago = NOW - Duration::days(7);
    let last_at = week_ago + Duration::MICROSECOND;
    stored
        .quotes
        .save(&[quote(last, "5", last_at), quote(expired, "5", week_ago)])
        .await
        .unwrap();
    stored
        .store(last, BarInterval::Hour, HOUR - Duration::DAY, &["9"])
        .await;

    for days in [&BASELINES[1..], &[]] {
        let prices = prices_of(&stored, &[last, expired, unquoted], days).await;

        let times: Vec<_> = prices
            .iter()
            .map(|read| read.in_force.map(|price| price.at))
            .collect();
        assert_eq!(times, [Some(last_at), None, None]);
        assert!(prices.iter().all(|read| read.closes.is_empty()));
    }
    assert_eq!(prices_of(&stored, &[], &BASELINES).await, []);
}

// The domain's `Alias` and the table's CHECK hold one rule in two places: an alias a migration lists
// and the domain refuses would fail every run of the news feed.
#[tokio::test]
async fn every_alias_of_the_migrated_catalog_reads_and_a_delisted_instrument_s_leave() {
    let stored = Stored::start().await;
    let url = DatabaseUrl::parse(stored.container.url()).unwrap();
    let catalog = MarketsInstrumentRepository::new(&pools(&out_of_reach(), &url));
    let kept: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT instrument_id, alias FROM barras.instrument_aliases \
         ORDER BY instrument_id, alias COLLATE \"C\"",
    )
    .fetch_all(&mut stored.connect().await)
    .await
    .unwrap();
    let read = async || {
        let aliases = catalog.aliases().await.unwrap();
        let pair =
            |one: &InstrumentAlias| (one.instrument.as_uuid(), one.alias.as_str().to_owned());
        aliases.iter().map(pair).collect::<Vec<_>>()
    };

    assert!(
        kept.iter()
            .any(|(_, alias)| alias == "grupo energia de bogota")
    );
    assert_eq!(read().await, kept);

    let bitcoin = stored.id_of("BTC-USD").await;
    stored.delist(bitcoin).await;
    let others: Vec<_> = kept
        .iter()
        .filter(|(id, _)| *id != bitcoin.as_uuid())
        .cloned()
        .collect();
    assert_eq!(others.len(), kept.len() - 2, "bitcoin and btc");
    assert_eq!(read().await, others);
}

#[tokio::test]
async fn a_read_pool_out_of_reach_is_an_outage_for_every_method() {
    let stored = Stored::start().await;
    let url = DatabaseUrl::parse(stored.container.url()).unwrap();
    let markets = MarketsMarketRepository::new(&pools(&url, &out_of_reach()));
    let every = InstrumentFilter::default();

    let charts = MarketsBarRepository::new(&pools(&url, &out_of_reach()));
    let quotes = MarketsQuoteRepository::new(&pools(&url, &out_of_reach()));
    let catalog = MarketsInstrumentRepository::new(&pools(&url, &out_of_reach()));
    let (page, popular, one, series, whole, prices, aliases) = tokio::join!(
        markets.page(&every, None, limit(50)),
        markets.popular(NOW, 10),
        markets.one(InstrumentId::generate()),
        charts.series(InstrumentId::generate(), BarInterval::Hour, HOUR..NOW),
        charts.whole_series(InstrumentId::generate(), NOW),
        quotes.prices(&[], &[], NOW),
        catalog.aliases(),
    );

    let codes = [
        page.unwrap_err().code(),
        popular.unwrap_err().code(),
        one.unwrap_err().code(),
        series.unwrap_err().code(),
        whole.unwrap_err().code(),
        prices.unwrap_err().code(),
        aliases.unwrap_err().code(),
    ];
    assert_eq!(codes, ["MARKETS_UNAVAILABLE"; 7]);
}
