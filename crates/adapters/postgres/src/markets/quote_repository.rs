//! `QuoteStore` on `barras.quotes_latest`. The quotes are written in one upsert of arrays, keyed
//! by instrument. One upsert takes each instrument once, as the port says: one given twice makes
//! Postgres refuse the statement, which answers as an outage.

use async_trait::async_trait;
use barras_kernel::InstrumentId;
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::market_change::MarketChange;
use barras_markets::domain::market_number::{MarketNumber, MarketNumberError, MarketPrice};
use barras_markets::domain::market_quote::MarketQuote;
use barras_markets::ports::QuoteStore;
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{StoreError, database};
use crate::Pools;

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "quotes_latest";

/// The latest quote of each instrument.
#[derive(Debug, Clone)]
pub struct MarketsQuoteRepository {
    primary: PgPool,
}

impl MarketsQuoteRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            primary: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl QuoteStore for MarketsQuoteRepository {
    async fn save(&self, quotes: &[MarketQuote]) -> Result<(), MarketsError> {
        let mut columns = QuoteColumns::default();
        for row in quotes.iter().copied().map(QuoteRow::from) {
            columns.push(row);
        }
        // The WHERE keeps a write that lands late from moving a quote back: the row stays as it
        // is when its own time is the newer.
        sqlx::query!(
            "INSERT INTO barras.quotes_latest AS kept
                 (instrument_id, price, change_24h, high_24h, low_24h, volume_24h,
                  quote_volume_24h, at)
             SELECT given.instrument_id, given.price, given.change_24h, given.high_24h,
                    given.low_24h, given.volume_24h, given.quote_volume_24h, given.at
             FROM UNNEST($1::uuid[], $2::numeric[], $3::numeric[], $4::numeric[], $5::numeric[],
                         $6::numeric[], $7::numeric[], $8::timestamptz[])
                  AS given (instrument_id, price, change_24h, high_24h, low_24h, volume_24h,
                            quote_volume_24h, at)
             ON CONFLICT (instrument_id) DO UPDATE
             SET price = excluded.price,
                 change_24h = excluded.change_24h,
                 high_24h = excluded.high_24h,
                 low_24h = excluded.low_24h,
                 volume_24h = excluded.volume_24h,
                 quote_volume_24h = excluded.quote_volume_24h,
                 at = excluded.at
             WHERE kept.at <= excluded.at",
            &columns.instruments,
            &columns.prices,
            &columns.changes,
            &columns.highs,
            &columns.lows,
            &columns.volumes,
            &columns.quote_volumes,
            &columns.times,
        )
        .execute(&self.primary)
        .await
        .map_err(database)?;
        Ok(())
    }
}

/// The columns of many rows, as the upsert takes them.
#[derive(Default)]
struct QuoteColumns {
    instruments: Vec<Uuid>,
    prices: Vec<Decimal>,
    changes: Vec<Decimal>,
    highs: Vec<Decimal>,
    lows: Vec<Decimal>,
    volumes: Vec<Decimal>,
    quote_volumes: Vec<Decimal>,
    times: Vec<OffsetDateTime>,
}

impl QuoteColumns {
    fn push(&mut self, row: QuoteRow) {
        self.instruments.push(row.instrument_id);
        self.prices.push(row.price);
        self.changes.push(row.change_24h);
        self.highs.push(row.high_24h);
        self.lows.push(row.low_24h);
        self.volumes.push(row.volume_24h);
        self.quote_volumes.push(row.quote_volume_24h);
        self.times.push(row.at);
    }
}

/// A row of `barras.quotes_latest`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct QuoteRow {
    pub(super) instrument_id: Uuid,
    pub(super) price: Decimal,
    pub(super) change_24h: Decimal,
    pub(super) high_24h: Decimal,
    pub(super) low_24h: Decimal,
    pub(super) volume_24h: Decimal,
    pub(super) quote_volume_24h: Decimal,
    pub(super) at: OffsetDateTime,
}

impl From<MarketQuote> for QuoteRow {
    fn from(quote: MarketQuote) -> Self {
        Self {
            instrument_id: quote.instrument.as_uuid(),
            price: quote.price.decimal(),
            change_24h: quote.change_24h.decimal(),
            high_24h: quote.high_24h.decimal(),
            low_24h: quote.low_24h.decimal(),
            volume_24h: quote.volume_24h.decimal(),
            quote_volume_24h: quote.quote_volume_24h.decimal(),
            at: quote.at,
        }
    }
}

impl TryFrom<QuoteRow> for MarketQuote {
    type Error = MarketsError;

    fn try_from(row: QuoteRow) -> Result<Self, Self::Error> {
        let unreadable = |_: MarketNumberError| StoreError::Unreadable { table: TABLE };
        Ok(Self {
            instrument: InstrumentId::from_uuid(row.instrument_id),
            price: MarketPrice::new(row.price).map_err(unreadable)?,
            change_24h: MarketChange::new(row.change_24h).map_err(unreadable)?,
            high_24h: MarketNumber::new(row.high_24h).map_err(unreadable)?,
            low_24h: MarketNumber::new(row.low_24h).map_err(unreadable)?,
            volume_24h: MarketNumber::new(row.volume_24h).map_err(unreadable)?,
            quote_volume_24h: MarketNumber::new(row.quote_volume_24h).map_err(unreadable)?,
            at: row.at,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn row() -> QuoteRow {
        QuoteRow {
            instrument_id: Uuid::from_u128(0x01a2_95e5_e000_7000_8000_0000_000a_0001),
            price: Decimal::new(642_505, 1),
            change_24h: Decimal::new(-150, 2),
            high_24h: Decimal::from(65_000),
            low_24h: Decimal::from(64_000),
            volume_24h: Decimal::new(12_345, 1),
            quote_volume_24h: Decimal::from(79_317_350),
            at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn a_quote_round_trips_through_its_row_each_figure_in_its_place() {
        let quote = MarketQuote::try_from(row()).unwrap();
        assert_eq!(quote.price.decimal(), row().price);
        assert_eq!(quote.change_24h.decimal(), row().change_24h);
        assert_eq!(quote.high_24h.decimal(), row().high_24h);
        assert_eq!(quote.low_24h.decimal(), row().low_24h);
        assert_eq!(QuoteRow::from(quote), row());
    }

    #[test]
    fn a_row_with_a_number_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut QuoteRow); 6] = [
            |row| row.price = Decimal::ZERO,
            |row| row.change_24h = Decimal::MAX,
            |row| row.high_24h = Decimal::NEGATIVE_ONE,
            |row| row.low_24h = Decimal::NEGATIVE_ONE,
            |row| row.volume_24h = Decimal::NEGATIVE_ONE,
            |row| row.quote_volume_24h = Decimal::NEGATIVE_ONE,
        ];
        for breaks in broken {
            let mut row = row();
            breaks(&mut row);
            let error = MarketQuote::try_from(row).unwrap_err();
            assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
        }
    }
}
