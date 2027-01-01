//! `TrendStore` on `barras.trends` and `barras.trend_history`. A run reads what it ranks and writes
//! the ranking on the primary; the list and an instrument's history are one statement each on the
//! read pool.

use std::ops::Range;

use async_trait::async_trait;
use barras_kernel::InstrumentId;
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::market_change::MarketChange;
use barras_markets::domain::market_listing::{MarketListing, SPARKLINE_CLOSES};
use barras_markets::domain::market_number::{MarketNumber, MarketNumberError};
use barras_markets::domain::symbol::Symbol;
use barras_markets::domain::trend::{
    TOP, Trend, TrendActivity, TrendListing, TrendRanking, TrendReason,
};
use barras_markets::domain::trend_history::TrendPoint;
use barras_markets::ports::TrendStore;
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::market_repository::MarketRow;
use super::{StoreError, database};
use crate::Pools;
use crate::person_lock::{Namespace, lock_whole};

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "trends";

/// The last ranking of the trends, and that of each hour.
#[derive(Debug, Clone)]
pub struct MarketsTrendRepository {
    primary: PgPool,
    /// `barras-ingest` alone writes the ranking, so a replica's lag only delays it.
    read: PgPool,
}

impl MarketsTrendRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            primary: pools.primary().clone(),
            read: pools.read().clone(),
        }
    }
}

#[async_trait]
impl TrendStore for MarketsTrendRepository {
    async fn activity(
        &self,
        quoted_after: OffsetDateTime,
        days: Range<OffsetDateTime>,
    ) -> Result<Vec<TrendActivity>, MarketsError> {
        // The days are at most 30 rows of each instrument, found through the bars' key.
        let rows = sqlx::query_as!(
            ActivityRow,
            r#"SELECT instrument.id, instrument.symbol, quote.change_24h, quote.volume_24h,
                      quote.quote_volume_24h, daily.volumes AS "daily_volumes!: Vec<Decimal>"
               FROM barras.quotes_latest AS quote
               JOIN barras.instruments AS instrument ON instrument.id = quote.instrument_id
               CROSS JOIN LATERAL (
                   SELECT COALESCE(array_agg(bar.volume), '{}') AS volumes
                   FROM barras.market_bars AS bar
                   WHERE bar.instrument_id = instrument.id
                     AND bar.interval = $2
                     AND bar.starts_at >= $3
                     AND bar.starts_at < $4
               ) AS daily
               WHERE instrument.delisted_at IS NULL AND quote.at > $1"#,
            quoted_after,
            BarInterval::Day.code(),
            days.start,
            days.end,
        )
        .fetch_all(&self.primary)
        .await
        .map_err(database)?;
        rows.into_iter().map(TrendActivity::try_from).collect()
    }

    async fn replace(&self, ranking: &TrendRanking) -> Result<Vec<InstrumentId>, MarketsError> {
        let columns = TrendColumns::from(ranking);
        let mut transaction = self.primary.begin().await.map_err(database)?;
        // Two replacements at once would each delete the ranking before the other's insert, and the
        // second insert would break the keys: under the lock the second waits, then deletes the
        // first's.
        lock_whole(&mut transaction, Namespace::Trends)
            .await
            .map_err(database)?;
        let mut last = sqlx::query!("DELETE FROM barras.trends RETURNING instrument_id, rank")
            .fetch_all(&mut *transaction)
            .await
            .map_err(database)?;
        // An array of arrays holds lists of one length alone, so each list of reasons is a text.
        sqlx::query!(
            "INSERT INTO barras.trends (instrument_id, score, rank, reasons, computed_at)
             SELECT given.instrument_id, given.score, given.rank,
                    string_to_array(given.reasons, ','), $5
             FROM UNNEST($1::uuid[], $2::int2[], $3::int8[], $4::text[])
                  AS given (instrument_id, score, rank, reasons)",
            &columns.instruments,
            &columns.scores,
            &columns.ranks,
            &columns.reasons,
            ranking.computed_at,
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        sqlx::query!(
            "INSERT INTO barras.trend_history (instrument_id, hour, score, rank)
             SELECT trend.instrument_id, $1, trend.score, trend.rank
             FROM barras.trends AS trend
             WHERE NOT EXISTS (SELECT FROM barras.trend_history AS kept WHERE kept.hour = $1)",
            ranking.computed_at.truncate_to_hour(),
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)?;
        last.sort_unstable_by_key(|row| row.rank);
        let top = last.into_iter().take(TOP as usize);
        Ok(top
            .map(|row| InstrumentId::from_uuid(row.instrument_id))
            .collect())
    }

    async fn list(&self, limit: u32) -> Result<Vec<TrendListing>, MarketsError> {
        // As `MarketsMarketRepository`'s lists do, it chooses the instruments first, so that the
        // bars are read of those alone.
        let rows = sqlx::query_as!(
            TrendRow,
            r#"SELECT ranked.id, ranked.symbol, ranked.name, ranked.class, ranked.currency,
                      ranked.onboarding_code, ranked.delisted_at, ranked.source,
                      quote.price AS "price?", quote.change_24h AS "change_24h?",
                      quote.high_24h AS "high_24h?", quote.low_24h AS "low_24h?",
                      quote.volume_24h AS "volume_24h?",
                      quote.quote_volume_24h AS "quote_volume_24h?", quote.at AS "at?",
                      recent.closes AS "closes!: Vec<Decimal>",
                      ranked.rank AS "rank?", ranked.score AS "score?",
                      ranked.reasons AS "reasons?", ranked.computed_at AS "computed_at?"
               FROM (
                   SELECT instrument.id, instrument.symbol, instrument.name, instrument.class,
                          instrument.currency, instrument.onboarding_code,
                          instrument.delisted_at, instrument.source,
                          trend.rank, trend.score, trend.reasons, trend.computed_at
                   FROM barras.trends AS trend
                   JOIN barras.instruments AS instrument ON instrument.id = trend.instrument_id
                   WHERE instrument.delisted_at IS NULL
                   ORDER BY trend.rank
                   LIMIT $1
               ) AS ranked
               LEFT JOIN barras.quotes_latest AS quote ON quote.instrument_id = ranked.id
               CROSS JOIN LATERAL (
                   SELECT COALESCE(array_agg(newest.close ORDER BY newest.starts_at), '{}')
                          AS closes
                   FROM (
                       SELECT bar.starts_at, bar.close
                       FROM barras.market_bars AS bar
                       WHERE bar.instrument_id = ranked.id AND bar.interval = $2
                       ORDER BY bar.starts_at DESC
                       LIMIT $3
                   ) AS newest
               ) AS recent
               ORDER BY ranked.rank"#,
            i64::from(limit),
            BarInterval::Hour.code(),
            i64::from(SPARKLINE_CLOSES),
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        let listings = rows.into_iter().map(|row| {
            let (listing, trend) = row.read()?;
            let trend = trend.ok_or(StoreError::Unreadable { table: TABLE })?;
            Ok(TrendListing { listing, trend })
        });
        listings.collect()
    }

    async fn history(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        starts: Range<OffsetDateTime>,
    ) -> Result<Option<Vec<TrendPoint>>, MarketsError> {
        let unit = match interval {
            BarInterval::Minute => "minute",
            BarInterval::Hour => "hour",
            BarInterval::Day => "day",
        };
        // An instrument never ranked in the span is one row, whose point is null: no row at all is
        // an id no instrument has. The zone goes by its name: in Postgres `-05` is five hours to
        // the east.
        let rows = sqlx::query_as!(
            PointRow,
            r#"SELECT point.starts_at AS "starts_at?", point.rank AS "rank?",
                      point.score AS "score?"
               FROM barras.instruments AS instrument
               LEFT JOIN LATERAL (
                   SELECT DISTINCT ON (1)
                          date_trunc($2, kept.hour, 'America/Bogota') AS starts_at,
                          kept.rank, kept.score
                   FROM barras.trend_history AS kept
                   WHERE kept.instrument_id = instrument.id
                     AND kept.hour >= $3 AND kept.hour < $4
                   ORDER BY 1, kept.rank, kept.score DESC
               ) AS point ON true
               WHERE instrument.id = $1
               ORDER BY point.starts_at"#,
            instrument.as_uuid(),
            unit,
            starts.start,
            starts.end,
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        if rows.is_empty() {
            return Ok(None);
        }
        let points = rows.into_iter().filter_map(PointRow::read);
        Ok(Some(points.collect::<Result<_, _>>()?))
    }

    async fn prune_history(&self, before: OffsetDateTime) -> Result<u64, MarketsError> {
        let deleted = sqlx::query!("DELETE FROM barras.trend_history WHERE hour < $1", before)
            .execute(&self.primary)
            .await
            .map_err(database)?;
        Ok(deleted.rows_affected())
    }
}

/// A point of an instrument's history, whose columns are null together when it has none.
#[derive(Debug, Clone)]
struct PointRow {
    starts_at: Option<OffsetDateTime>,
    rank: Option<i16>,
    score: Option<i16>,
}

impl PointRow {
    fn read(self) -> Option<Result<TrendPoint, StoreError>> {
        let (starts_at, rank, score) = (self.starts_at?, self.rank?, self.score?);
        let point = match (rank.try_into(), score.try_into()) {
            (Ok(rank), Ok(score)) => Ok(TrendPoint {
                starts_at,
                rank,
                score,
            }),
            _ => Err(StoreError::Unreadable {
                table: "trend_history",
            }),
        };
        Some(point)
    }
}

/// What an instrument did, as its quote and its days have it.
#[derive(Debug, Clone)]
struct ActivityRow {
    id: Uuid,
    symbol: String,
    change_24h: Decimal,
    volume_24h: Decimal,
    quote_volume_24h: Decimal,
    daily_volumes: Vec<Decimal>,
}

impl TryFrom<ActivityRow> for TrendActivity {
    type Error = MarketsError;

    fn try_from(row: ActivityRow) -> Result<Self, Self::Error> {
        let of = |table| move |_: MarketNumberError| StoreError::Unreadable { table };
        let days = row.daily_volumes.into_iter().map(MarketNumber::new);
        Ok(Self {
            instrument: InstrumentId::from_uuid(row.id),
            symbol: Symbol::new(&row.symbol).map_err(|_| StoreError::Unreadable {
                table: "instruments",
            })?,
            change_24h: MarketChange::new(row.change_24h).map_err(of("quotes_latest"))?,
            volume_24h: MarketNumber::new(row.volume_24h).map_err(of("quotes_latest"))?,
            quote_volume_24h: MarketNumber::new(row.quote_volume_24h)
                .map_err(of("quotes_latest"))?,
            daily_volumes: days.collect::<Result<_, _>>().map_err(of("market_bars"))?,
        })
    }
}

/// The ranking as the arrays the insert takes, one value of each per instrument.
#[derive(Debug, Default)]
struct TrendColumns {
    instruments: Vec<Uuid>,
    scores: Vec<i16>,
    ranks: Vec<i64>,
    /// The codes, joined by commas, which none holds.
    reasons: Vec<String>,
}

impl From<&TrendRanking> for TrendColumns {
    fn from(ranking: &TrendRanking) -> Self {
        let mut columns = Self::default();
        for one in &ranking.items {
            columns.instruments.push(one.instrument.as_uuid());
            columns.scores.push(one.score.into());
            columns.ranks.push(one.rank.into());
            let codes: Vec<_> = one.reasons.iter().map(|reason| reason.code()).collect();
            columns.reasons.push(codes.join(","));
        }
        columns
    }
}

/// An instrument's listing with its trend, whose columns are null together when it has none: the
/// row of `MarketRow`, whose columns the macro cannot take from another struct, and four more.
#[derive(Debug, Clone)]
pub(super) struct TrendRow {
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
    pub(super) rank: Option<i16>,
    pub(super) score: Option<i16>,
    pub(super) reasons: Option<Vec<String>>,
    pub(super) computed_at: Option<OffsetDateTime>,
}

impl TrendRow {
    pub(super) fn read(self) -> Result<(MarketListing, Option<Trend>), MarketsError> {
        let trend = match (self.rank, self.score, self.reasons, self.computed_at) {
            (Some(rank), Some(score), Some(reasons), Some(computed_at)) => {
                Some(trend(rank, score, &reasons, computed_at)?)
            }
            _ => None,
        };
        let listing = MarketListing::try_from(MarketRow {
            id: self.id,
            symbol: self.symbol,
            name: self.name,
            class: self.class,
            currency: self.currency,
            onboarding_code: self.onboarding_code,
            delisted_at: self.delisted_at,
            source: self.source,
            price: self.price,
            change_24h: self.change_24h,
            high_24h: self.high_24h,
            low_24h: self.low_24h,
            volume_24h: self.volume_24h,
            quote_volume_24h: self.quote_volume_24h,
            at: self.at,
            closes: self.closes,
        })?;
        Ok((listing, trend))
    }
}

fn trend(
    rank: i16,
    score: i16,
    reasons: &[String],
    computed_at: OffsetDateTime,
) -> Result<Trend, StoreError> {
    let unreadable = || StoreError::Unreadable { table: TABLE };
    let reasons = reasons.iter().map(|code| TrendReason::parse(code));
    Ok(Trend {
        rank: rank.try_into().map_err(|_| unreadable())?,
        score: score.try_into().map_err(|_| unreadable())?,
        reasons: reasons
            .collect::<Result<_, _>>()
            .map_err(|_| unreadable())?,
        computed_at,
    })
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    const AT: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn row() -> ActivityRow {
        ActivityRow {
            id: Uuid::from_u128(0x01a2_95e5_e000_7000_8000_0000_000a_0001),
            symbol: "BTC-USD".to_owned(),
            change_24h: Decimal::new(-150, 2),
            volume_24h: Decimal::from(1),
            quote_volume_24h: Decimal::from(2),
            daily_volumes: vec![Decimal::from(3), Decimal::from(4)],
        }
    }

    #[test]
    fn an_activity_is_read_column_by_column() {
        let activity = TrendActivity::try_from(row()).unwrap();
        let numbers = [activity.volume_24h, activity.quote_volume_24h];
        assert_eq!(
            numbers.map(MarketNumber::decimal),
            [Decimal::ONE, Decimal::TWO]
        );
        assert_eq!(activity.change_24h.decimal(), Decimal::new(-150, 2));
        let days = activity.daily_volumes.iter().map(|day| day.decimal());
        assert!(days.eq([Decimal::from(3), Decimal::from(4)]));
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut ActivityRow); 5] = [
            |row| row.symbol = "btc-usd".to_owned(),
            |row| row.change_24h = Decimal::MAX,
            |row| row.volume_24h = Decimal::NEGATIVE_ONE,
            |row| row.quote_volume_24h = Decimal::NEGATIVE_ONE,
            |row| row.daily_volumes = vec![Decimal::NEGATIVE_ONE],
        ];
        for breaks in broken {
            let mut row = row();
            breaks(&mut row);
            let error = TrendActivity::try_from(row).unwrap_err();
            assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
        }
        for (rank, score, reason) in [
            (-1, 50, "PRICE_UP"),
            (1, 256, "PRICE_UP"),
            (1, 50, "BUY_NOW"),
        ] {
            assert!(trend(rank, score, &[reason.to_owned()], AT).is_err());
        }
    }

    #[test]
    fn a_point_is_read_column_by_column_or_is_unreadable_or_none() {
        let row = PointRow {
            starts_at: Some(AT),
            rank: Some(3),
            score: Some(87),
        };
        let read = row.clone().read().unwrap().unwrap();
        assert_eq!((read.starts_at, read.rank, read.score), (AT, 3, 87));
        for (rank, score) in [(-1, 87), (3, 256)] {
            let broken = PointRow {
                rank: Some(rank),
                score: Some(score),
                ..row.clone()
            };
            assert!(broken.read().unwrap().is_err());
        }
        let none = PointRow {
            starts_at: None,
            ..row
        };
        assert!(none.read().is_none());
    }
}
