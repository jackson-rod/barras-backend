//! `MarketStore` on `barras.instruments`, `barras.quotes_latest`, `barras.market_bars` and, for an
//! instrument's page, `barras.trends`. Each method is one statement on the read pool. The two that read sparklines choose their instruments
//! first, in a subquery with the limit, so that the bars are read of those alone: 24 rows of each,
//! backwards through the bars' key.

use async_trait::async_trait;
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{InstrumentId, Page, PageLimit};
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::instrument::{self, Instrument, InstrumentFilter};
use barras_markets::domain::instrument_class::InstrumentClass;
use barras_markets::domain::market_listing::{MarketListing, QuotedInstrument, SPARKLINE_CLOSES};
use barras_markets::domain::market_number::{MarketNumberError, MarketPrice};
use barras_markets::domain::market_quote::MarketQuote;
use barras_markets::domain::trend::TrendingInstrument;
use barras_markets::ports::MarketStore;
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::instrument_repository::InstrumentRow;
use super::quote_repository::QuoteRow;
use super::trend_repository::TrendRow;
use super::{StoreError, database};
use crate::Pools;

/// The instruments with their prices, as Mercados reads them.
#[derive(Debug, Clone)]
pub struct MarketsMarketRepository {
    /// `barras-ingest` alone writes the prices, so a replica's lag only delays them.
    read: PgPool,
}

impl MarketsMarketRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            read: pools.read().clone(),
        }
    }
}

#[async_trait]
impl MarketStore for MarketsMarketRepository {
    async fn page(
        &self,
        filter: &InstrumentFilter,
        after: Option<InstrumentId>,
        limit: PageLimit,
    ) -> Result<Page<MarketListing>, MarketsError> {
        // The filter and the place are those of `MarketsInstrumentRepository::page`.
        let rows = sqlx::query_as!(
            MarketRow,
            r#"SELECT listed.id, listed.symbol, listed.name, listed.class, listed.currency,
                      listed.onboarding_code, listed.delisted_at, listed.source,
                      quote.price AS "price?", quote.change_24h AS "change_24h?",
                      quote.high_24h AS "high_24h?", quote.low_24h AS "low_24h?",
                      quote.volume_24h AS "volume_24h?",
                      quote.quote_volume_24h AS "quote_volume_24h?", quote.at AS "at?",
                      recent.closes AS "closes!: Vec<Decimal>"
               FROM (
                   SELECT id, symbol, name, class, currency, onboarding_code, delisted_at, source
                   FROM barras.instruments
                   WHERE delisted_at IS NULL
                     AND ($1::text IS NULL OR class = $1)
                     AND ($2::text IS NULL
                          OR strpos(lower(name), lower($2)) > 0
                          OR strpos(lower(symbol), lower($2)) > 0)
                     AND ($3::uuid IS NULL
                          OR (name, id) > (SELECT start.name, start.id
                                           FROM barras.instruments AS start
                                           WHERE start.id = $3))
                   ORDER BY name, id
                   LIMIT $4
               ) AS listed
               LEFT JOIN barras.quotes_latest AS quote ON quote.instrument_id = listed.id
               CROSS JOIN LATERAL (
                   SELECT COALESCE(array_agg(newest.close ORDER BY newest.starts_at), '{}')
                          AS closes
                   FROM (
                       SELECT bar.starts_at, bar.close
                       FROM barras.market_bars AS bar
                       WHERE bar.instrument_id = listed.id AND bar.interval = $5
                       ORDER BY bar.starts_at DESC
                       LIMIT $6
                   ) AS newest
               ) AS recent
               ORDER BY listed.name, listed.id"#,
            filter.class.map(InstrumentClass::code),
            filter.text.as_ref().map(|text| text.as_str()),
            after.map(|id| id.as_uuid()),
            i64::from(limit.get()) + 1,
            BarInterval::Hour.code(),
            i64::from(SPARKLINE_CLOSES),
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        instrument::page_of(listings(rows)?, limit, MarketListing::id)
    }

    async fn popular(
        &self,
        quoted_after: OffsetDateTime,
        limit: u32,
    ) -> Result<Vec<MarketListing>, MarketsError> {
        let rows = sqlx::query_as!(
            MarketRow,
            r#"SELECT ranked.id, ranked.symbol, ranked.name, ranked.class, ranked.currency,
                      ranked.onboarding_code, ranked.delisted_at, ranked.source,
                      ranked.price AS "price?", ranked.change_24h AS "change_24h?",
                      ranked.high_24h AS "high_24h?", ranked.low_24h AS "low_24h?",
                      ranked.volume_24h AS "volume_24h?",
                      ranked.quote_volume_24h AS "quote_volume_24h?", ranked.at AS "at?",
                      recent.closes AS "closes!: Vec<Decimal>"
               FROM (
                   SELECT instrument.id, instrument.symbol, instrument.name, instrument.class,
                          instrument.currency, instrument.onboarding_code,
                          instrument.delisted_at, instrument.source,
                          quote.price, quote.change_24h, quote.high_24h, quote.low_24h,
                          quote.volume_24h, quote.quote_volume_24h, quote.at
                   FROM barras.instruments AS instrument
                   JOIN barras.quotes_latest AS quote ON quote.instrument_id = instrument.id
                   WHERE instrument.delisted_at IS NULL
                     AND instrument.class = $1
                     AND quote.at > $2
                   ORDER BY quote.quote_volume_24h DESC, instrument.id
                   LIMIT $3
               ) AS ranked
               CROSS JOIN LATERAL (
                   SELECT COALESCE(array_agg(newest.close ORDER BY newest.starts_at), '{}')
                          AS closes
                   FROM (
                       SELECT bar.starts_at, bar.close
                       FROM barras.market_bars AS bar
                       WHERE bar.instrument_id = ranked.id AND bar.interval = $4
                       ORDER BY bar.starts_at DESC
                       LIMIT $5
                   ) AS newest
               ) AS recent
               ORDER BY ranked.quote_volume_24h DESC, ranked.id"#,
            InstrumentClass::Crypto.code(),
            quoted_after,
            i64::from(limit),
            BarInterval::Hour.code(),
            i64::from(SPARKLINE_CLOSES),
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        listings(rows)
    }

    async fn one(&self, id: InstrumentId) -> Result<Option<TrendingInstrument>, MarketsError> {
        // No closes: the page of an instrument has its chart in place of a sparkline. A delisted
        // instrument has no trend, though the last ranking may still hold it.
        let row = sqlx::query_as!(
            TrendRow,
            r#"SELECT instrument.id, instrument.symbol, instrument.name, instrument.class,
                      instrument.currency, instrument.onboarding_code,
                      instrument.delisted_at, instrument.source,
                      quote.price AS "price?", quote.change_24h AS "change_24h?",
                      quote.high_24h AS "high_24h?", quote.low_24h AS "low_24h?",
                      quote.volume_24h AS "volume_24h?",
                      quote.quote_volume_24h AS "quote_volume_24h?", quote.at AS "at?",
                      '{}'::numeric[] AS "closes!: Vec<Decimal>",
                      trend.rank AS "rank?", trend.score AS "score?",
                      trend.reasons AS "reasons?", trend.computed_at AS "computed_at?"
               FROM barras.instruments AS instrument
               LEFT JOIN barras.quotes_latest AS quote ON quote.instrument_id = instrument.id
               LEFT JOIN barras.trends AS trend
                    ON trend.instrument_id = instrument.id AND instrument.delisted_at IS NULL
               WHERE instrument.id = $1"#,
            id.as_uuid(),
        )
        .fetch_optional(&self.read)
        .await
        .map_err(database)?;
        let Some((listing, trend)) = row.map(TrendRow::read).transpose()? else {
            return Ok(None);
        };
        Ok(Some(TrendingInstrument {
            market: listing.market,
            trend,
        }))
    }
}

pub(super) fn listings(rows: Vec<MarketRow>) -> Result<Vec<MarketListing>, MarketsError> {
    rows.into_iter().map(MarketListing::try_from).collect()
}

/// An instrument with its quote, whose columns are null together when it has none, and the closes
/// of its sparkline, the oldest first.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct MarketRow {
    pub(super) id: Uuid,
    pub(super) symbol: String,
    pub(super) name: String,
    pub(super) class: String,
    pub(super) currency: String,
    pub(super) onboarding_code: Option<String>,
    pub(super) delisted_at: Option<OffsetDateTime>,
    pub(super) source: Option<String>,
    pub(super) price: Option<Decimal>,
    pub(super) change_24h: Option<Decimal>,
    pub(super) high_24h: Option<Decimal>,
    pub(super) low_24h: Option<Decimal>,
    pub(super) volume_24h: Option<Decimal>,
    pub(super) quote_volume_24h: Option<Decimal>,
    pub(super) at: Option<OffsetDateTime>,
    pub(super) closes: Vec<Decimal>,
}

impl MarketRow {
    /// The row of the quote; none when the instrument has none.
    fn quote(&self) -> Option<QuoteRow> {
        Some(QuoteRow {
            instrument_id: self.id,
            price: self.price?,
            change_24h: self.change_24h?,
            high_24h: self.high_24h?,
            low_24h: self.low_24h?,
            volume_24h: self.volume_24h?,
            quote_volume_24h: self.quote_volume_24h?,
            at: self.at?,
        })
    }
}

impl From<MarketListing> for MarketRow {
    fn from(MarketListing { market, sparkline }: MarketListing) -> Self {
        let instrument = InstrumentRow::from(market.instrument);
        let quote = market.quote.map(QuoteRow::from);
        let quote = quote.as_ref();
        Self {
            id: instrument.id,
            symbol: instrument.symbol,
            name: instrument.name,
            class: instrument.class,
            currency: instrument.currency,
            onboarding_code: instrument.onboarding_code,
            delisted_at: market.delisted_at,
            source: market.source,
            price: quote.map(|quote| quote.price),
            change_24h: quote.map(|quote| quote.change_24h),
            high_24h: quote.map(|quote| quote.high_24h),
            low_24h: quote.map(|quote| quote.low_24h),
            volume_24h: quote.map(|quote| quote.volume_24h),
            quote_volume_24h: quote.map(|quote| quote.quote_volume_24h),
            at: quote.map(|quote| quote.at),
            closes: sparkline.into_iter().map(MarketPrice::decimal).collect(),
        }
    }
}

impl TryFrom<MarketRow> for MarketListing {
    type Error = MarketsError;

    fn try_from(row: MarketRow) -> Result<Self, Self::Error> {
        let unreadable = |_: MarketNumberError| StoreError::Unreadable {
            table: "market_bars",
        };
        let quote = row.quote().map(MarketQuote::try_from).transpose()?;
        let instrument = Instrument::try_from(InstrumentRow {
            id: row.id,
            symbol: row.symbol,
            name: row.name,
            class: row.class,
            currency: row.currency,
            onboarding_code: row.onboarding_code,
        })?;
        let closes = row.closes.into_iter().map(MarketPrice::new);
        Ok(Self {
            market: QuotedInstrument {
                instrument,
                delisted_at: row.delisted_at,
                source: row.source,
                quote,
            },
            sparkline: closes.collect::<Result<_, _>>().map_err(unreadable)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn row() -> MarketRow {
        MarketRow {
            id: Uuid::from_u128(0x01a2_95e5_e000_7000_8000_0000_000a_0001),
            symbol: "BTC-USD".to_owned(),
            name: "Bitcoin".to_owned(),
            class: "crypto".to_owned(),
            currency: "USD".to_owned(),
            onboarding_code: Some("btc".to_owned()),
            delisted_at: Some(OffsetDateTime::UNIX_EPOCH),
            source: Some("bitstamp".to_owned()),
            price: Some(Decimal::from(1)),
            change_24h: Some(Decimal::new(-150, 2)),
            high_24h: Some(Decimal::from(3)),
            low_24h: Some(Decimal::from(4)),
            volume_24h: Some(Decimal::from(5)),
            quote_volume_24h: Some(Decimal::from(6)),
            at: Some(OffsetDateTime::UNIX_EPOCH),
            closes: vec![Decimal::from(7), Decimal::from(8)],
        }
    }

    #[test]
    fn a_listing_round_trips_through_its_row_with_a_quote_and_without() {
        let quoted = MarketListing::try_from(row()).unwrap();
        assert_eq!(quoted.market.quote.unwrap().price.decimal(), Decimal::ONE);
        assert_eq!(MarketRow::from(quoted), row());

        let unquoted = MarketRow {
            price: None,
            change_24h: None,
            high_24h: None,
            low_24h: None,
            volume_24h: None,
            quote_volume_24h: None,
            at: None,
            closes: vec![],
            ..row()
        };
        let listing = MarketListing::try_from(unquoted.clone()).unwrap();
        assert_eq!(listing.market.quote, None);
        assert_eq!(MarketRow::from(listing), unquoted);
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut MarketRow); 3] = [
            |row| row.symbol = "btc-usd".to_owned(),
            |row| row.price = Some(Decimal::ZERO),
            |row| row.closes = vec![Decimal::ZERO],
        ];
        for breaks in broken {
            let mut row = row();
            breaks(&mut row);
            let error = MarketListing::try_from(row).unwrap_err();
            assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
        }
    }
}
