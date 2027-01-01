//! `BarStore` on `barras.market_bars`. Each method is one statement. The bars are written in one
//! upsert of arrays, keyed by instrument, interval and start. One upsert takes each key once, as
//! the port says: one given twice makes Postgres refuse the statement, which answers as an outage.
//! The reads of `barras-ingest` are on the primary, since a run reads what the one before it wrote;
//! a chart's, `series` and `whole_series`, are on the read pool.

use std::ops::Range;

use async_trait::async_trait;
use barras_kernel::{Currency, InstrumentId};
use barras_markets::domain::bar::{
    Bar, BarError, BarFigures, BarSeries, InstrumentBar, InstrumentClose, SeriesBar, SeriesInterval,
};
use barras_markets::domain::bar_coverage::StoredBars;
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::bogota_days::closing_span_of;
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::market_number::{MarketNumber, MarketPrice};
use barras_markets::ports::{BarStore, StoredCoverage};
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::{StoreError, database};
use crate::Pools;

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "market_bars";

/// The bars of each instrument.
#[derive(Debug, Clone)]
pub struct MarketsBarRepository {
    primary: PgPool,
    read: PgPool,
}

impl MarketsBarRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            primary: pools.primary().clone(),
            read: pools.read().clone(),
        }
    }
}

#[async_trait]
impl BarStore for MarketsBarRepository {
    async fn save(&self, bars: &[InstrumentBar]) -> Result<(), MarketsError> {
        let mut columns = BarColumns::default();
        for row in bars.iter().copied().map(BarRow::from) {
            columns.push(row);
        }
        sqlx::query!(
            "INSERT INTO barras.market_bars
                 (instrument_id, interval, starts_at, open, high, low, close, volume)
             SELECT given.instrument_id, given.interval, given.starts_at, given.open, given.high,
                    given.low, given.close, given.volume
             FROM UNNEST($1::uuid[], $2::text[], $3::timestamptz[], $4::numeric[], $5::numeric[],
                         $6::numeric[], $7::numeric[], $8::numeric[])
                  AS given (instrument_id, interval, starts_at, open, high, low, close, volume)
             ON CONFLICT (instrument_id, interval, starts_at) DO UPDATE
             SET open = excluded.open,
                 high = excluded.high,
                 low = excluded.low,
                 close = excluded.close,
                 volume = excluded.volume",
            &columns.instruments,
            &columns.intervals,
            &columns.starts,
            &columns.opens,
            &columns.highs,
            &columns.lows,
            &columns.closes,
            &columns.volumes,
        )
        .execute(&self.primary)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn coverage(
        &self,
        instruments: &[InstrumentId],
        now: OffsetDateTime,
    ) -> Result<Vec<StoredCoverage>, MarketsError> {
        let ids: Vec<Uuid> = instruments.iter().map(|id| id.as_uuid()).collect();
        let codes = BarInterval::ALL.map(|interval| interval.code().to_owned());
        let lengths = BarInterval::ALL.map(|interval| interval.duration().whole_seconds());
        let recent = BarInterval::ALL.map(|interval| now - interval.mended_for());
        // Each part steps through the key of one instrument and interval, and stops: at its first
        // or last row, or at the start of the recent bars. So the 43,200 minutes of an instrument are
        // never read whole.
        //
        // The recent bars are read from the last one before them, since a hole that ends among
        // them may have begun long before; that one bar is where `lag` has no bar to give.
        let rows = sqlx::query_as!(
            CoverageRow,
            r#"SELECT asked.id AS "instrument_id!",
                      span.interval AS "interval!",
                      oldest.starts_at AS "oldest!",
                      COALESCE(hole.starts_after, newest.starts_at) AS "newest!"
               FROM UNNEST($1::uuid[]) AS asked (id)
               CROSS JOIN UNNEST($2::text[], $3::int8[], $4::timestamptz[])
                    AS span (interval, seconds, recent_from)
               CROSS JOIN LATERAL (
                   SELECT bar.starts_at
                   FROM barras.market_bars AS bar
                   WHERE bar.instrument_id = asked.id AND bar.interval = span.interval
                   ORDER BY bar.starts_at
                   LIMIT 1
               ) AS oldest
               CROSS JOIN LATERAL (
                   SELECT bar.starts_at
                   FROM barras.market_bars AS bar
                   WHERE bar.instrument_id = asked.id AND bar.interval = span.interval
                   ORDER BY bar.starts_at DESC
                   LIMIT 1
               ) AS newest
               LEFT JOIN LATERAL (
                   SELECT recent.starts_after
                   FROM (
                       SELECT bar.starts_at,
                              lag(bar.starts_at) OVER (ORDER BY bar.starts_at) AS starts_after
                       FROM barras.market_bars AS bar
                       WHERE bar.instrument_id = asked.id AND bar.interval = span.interval
                         AND bar.starts_at >= COALESCE(
                             (SELECT before.starts_at
                              FROM barras.market_bars AS before
                              WHERE before.instrument_id = asked.id
                                AND before.interval = span.interval
                                AND before.starts_at < span.recent_from
                              ORDER BY before.starts_at DESC
                              LIMIT 1),
                             span.recent_from)
                   ) AS recent
                   WHERE recent.starts_at
                         > recent.starts_after + make_interval(secs => span.seconds)
                   ORDER BY recent.starts_at
                   LIMIT 1
               ) AS hole ON true"#,
            &ids,
            &codes,
            &lengths,
            &recent,
        )
        .fetch_all(&self.primary)
        .await
        .map_err(database)?;
        rows.into_iter().map(StoredCoverage::try_from).collect()
    }

    async fn series(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        starts: Range<OffsetDateTime>,
    ) -> Result<Option<BarSeries>, MarketsError> {
        // An instrument with no bar in the range is one row, whose bar is null: no row at all is an
        // id no instrument has.
        let rows = sqlx::query_as!(
            SeriesRow,
            r#"SELECT instrument.currency, false AS "weekly!",
                      bar.starts_at AS "starts_at?", bar.open AS "open?", bar.high AS "high?",
                      bar.low AS "low?", bar.close AS "close?", bar.volume AS "volume?"
               FROM barras.instruments AS instrument
               LEFT JOIN barras.market_bars AS bar
                    ON bar.instrument_id = instrument.id
                   AND bar.interval = $2
                   AND bar.starts_at >= $3
                   AND bar.starts_at < $4
               WHERE instrument.id = $1
               ORDER BY bar.starts_at"#,
            instrument.as_uuid(),
            interval.code(),
            starts.start,
            starts.end,
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        series(rows, interval)
    }

    async fn whole_series(
        &self,
        instrument: InstrumentId,
        daily_from: OffsetDateTime,
    ) -> Result<Option<BarSeries>, MarketsError> {
        // The oldest day decides whether a bar is a day or a week, and either groups the same rows,
        // one a day over some 15 years, found through the bars' key. The zone goes by its name: in
        // Postgres `-05` is five hours to the east.
        let rows = sqlx::query_as!(
            SeriesRow,
            r#"SELECT instrument.currency,
                      COALESCE(oldest.starts_at < $3, false) AS "weekly!",
                      bar.starts_at AS "starts_at?", bar.open AS "open?", bar.high AS "high?",
                      bar.low AS "low?", bar.close AS "close?", bar.volume AS "volume?"
               FROM barras.instruments AS instrument
               LEFT JOIN LATERAL (
                   SELECT day.starts_at
                   FROM barras.market_bars AS day
                   WHERE day.instrument_id = instrument.id AND day.interval = $2
                   ORDER BY day.starts_at
                   LIMIT 1
               ) AS oldest ON true
               LEFT JOIN LATERAL (
                   SELECT CASE WHEN oldest.starts_at < $3
                               THEN date_trunc('week', day.starts_at, 'America/Bogota')
                               ELSE day.starts_at
                          END AS starts_at,
                          (array_agg(day.open ORDER BY day.starts_at))[1] AS open,
                          max(day.high) AS high,
                          min(day.low) AS low,
                          (array_agg(day.close ORDER BY day.starts_at DESC))[1] AS close,
                          sum(day.volume) AS volume
                   FROM barras.market_bars AS day
                   WHERE day.instrument_id = instrument.id AND day.interval = $2
                   GROUP BY 1
               ) AS bar ON true
               WHERE instrument.id = $1
               ORDER BY bar.starts_at"#,
            instrument.as_uuid(),
            BarInterval::Day.code(),
            daily_from,
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        series(rows, BarInterval::Day)
    }

    async fn closes(
        &self,
        interval: BarInterval,
        day: Date,
    ) -> Result<Vec<InstrumentClose>, MarketsError> {
        let span = closing_span_of(day);
        // One step back from the end of the day, 7 days at most, for each of the catalog's few instruments, through
        // the bars' key.
        let rows = sqlx::query!(
            "SELECT instrument.id, last_bar.close
             FROM barras.instruments AS instrument
             CROSS JOIN LATERAL (
                 SELECT bar.close
                 FROM barras.market_bars AS bar
                 WHERE bar.instrument_id = instrument.id AND bar.interval = $1
                   AND bar.starts_at >= $2 AND bar.starts_at < $3
                 ORDER BY bar.starts_at DESC
                 LIMIT 1
             ) AS last_bar",
            interval.code(),
            span.start,
            span.end,
        )
        .fetch_all(&self.primary)
        .await
        .map_err(database)?;
        let closes = rows.into_iter().map(|row| {
            Ok(InstrumentClose {
                instrument: InstrumentId::from_uuid(row.id),
                close: MarketPrice::new(row.close).map_err(|_| unreadable())?,
            })
        });
        closes.collect()
    }

    async fn instruments(&self) -> Result<Vec<InstrumentId>, MarketsError> {
        // The first bar of each of the catalog's few instruments, found in the key's order. DISTINCT
        // over the bars would read every one of them, and an EXISTS, which has no order, can too
        // for an instrument that has none.
        let ids = sqlx::query_scalar!(
            "SELECT instrument.id
             FROM barras.instruments AS instrument
             CROSS JOIN LATERAL (
                 SELECT
                 FROM barras.market_bars AS bar
                 WHERE bar.instrument_id = instrument.id
                 ORDER BY bar.interval, bar.starts_at
                 LIMIT 1
             ) AS first_bar
             ORDER BY instrument.id",
        )
        .fetch_all(&self.primary)
        .await
        .map_err(database)?;
        Ok(ids.into_iter().map(InstrumentId::from_uuid).collect())
    }

    async fn prune(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        before: OffsetDateTime,
    ) -> Result<u64, MarketsError> {
        let deleted = sqlx::query!(
            "DELETE FROM barras.market_bars AS bar
             WHERE bar.instrument_id = $1 AND bar.interval = $2 AND bar.starts_at < $3",
            instrument.as_uuid(),
            interval.code(),
            before,
        )
        .execute(&self.primary)
        .await
        .map_err(database)?;
        Ok(deleted.rows_affected())
    }
}

fn unreadable() -> StoreError {
    StoreError::Unreadable { table: TABLE }
}

/// What `coverage` reads of an instrument and an interval.
#[derive(Debug, Clone)]
struct CoverageRow {
    instrument_id: Uuid,
    interval: String,
    oldest: OffsetDateTime,
    newest: OffsetDateTime,
}

impl TryFrom<CoverageRow> for StoredCoverage {
    type Error = MarketsError;

    fn try_from(row: CoverageRow) -> Result<Self, Self::Error> {
        Ok(Self {
            instrument: InstrumentId::from_uuid(row.instrument_id),
            interval: BarInterval::parse(&row.interval).map_err(|_| unreadable())?,
            stored: StoredBars {
                oldest: row.oldest,
                newest: row.newest,
            },
        })
    }
}

/// What a chart reads: the instrument's currency, whether its bars are weeks, and one of them, whose
/// columns are null together when it has none.
#[derive(Debug, Clone)]
struct SeriesRow {
    currency: String,
    weekly: bool,
    starts_at: Option<OffsetDateTime>,
    open: Option<Decimal>,
    high: Option<Decimal>,
    low: Option<Decimal>,
    close: Option<Decimal>,
    volume: Option<Decimal>,
}

impl SeriesRow {
    fn bar(self) -> Option<Result<SeriesBar, BarError>> {
        let starts_at = self.starts_at?;
        let prices = [self.open?, self.high?, self.low?, self.close?];
        let figures = figures(prices, self.volume?);
        Some(figures.and_then(|figures| SeriesBar::new(starts_at, figures)))
    }
}

/// The series the rows make, of the interval kept or of weeks; none when there is no row.
fn series(rows: Vec<SeriesRow>, kept: BarInterval) -> Result<Option<BarSeries>, MarketsError> {
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let currency = Currency::new(&first.currency).map_err(|_| StoreError::Unreadable {
        table: "instruments",
    })?;
    let interval = if first.weekly {
        SeriesInterval::Week
    } else {
        SeriesInterval::Kept(kept)
    };
    let bars = rows
        .into_iter()
        .filter_map(SeriesRow::bar)
        .collect::<Result<_, _>>()
        .map_err(|_| unreadable())?;
    Ok(Some(BarSeries {
        currency,
        interval,
        bars,
    }))
}

/// The columns of many rows, as the upsert takes them.
#[derive(Default)]
struct BarColumns {
    instruments: Vec<Uuid>,
    intervals: Vec<String>,
    starts: Vec<OffsetDateTime>,
    opens: Vec<Decimal>,
    highs: Vec<Decimal>,
    lows: Vec<Decimal>,
    closes: Vec<Decimal>,
    volumes: Vec<Decimal>,
}

impl BarColumns {
    fn push(&mut self, row: BarRow) {
        self.instruments.push(row.instrument_id);
        self.intervals.push(row.interval);
        self.starts.push(row.starts_at);
        self.opens.push(row.open);
        self.highs.push(row.high);
        self.lows.push(row.low);
        self.closes.push(row.close);
        self.volumes.push(row.volume);
    }
}

/// A row of `barras.market_bars`.
#[derive(Debug, Clone, PartialEq)]
struct BarRow {
    instrument_id: Uuid,
    interval: String,
    starts_at: OffsetDateTime,
    open: Decimal,
    high: Decimal,
    low: Decimal,
    close: Decimal,
    volume: Decimal,
}

impl From<InstrumentBar> for BarRow {
    fn from(InstrumentBar { instrument, bar }: InstrumentBar) -> Self {
        let figures = bar.figures();
        Self {
            instrument_id: instrument.as_uuid(),
            interval: bar.interval().code().to_owned(),
            starts_at: bar.starts_at(),
            open: figures.open.decimal(),
            high: figures.high.decimal(),
            low: figures.low.decimal(),
            close: figures.close.decimal(),
            volume: figures.volume.decimal(),
        }
    }
}

impl TryFrom<BarRow> for InstrumentBar {
    type Error = MarketsError;

    fn try_from(row: BarRow) -> Result<Self, Self::Error> {
        let interval = BarInterval::parse(&row.interval).map_err(|_| unreadable())?;
        let prices = [row.open, row.high, row.low, row.close];
        let bar = figures(prices, row.volume)
            .and_then(|figures| Bar::new(interval, row.starts_at, figures));
        Ok(Self {
            instrument: InstrumentId::from_uuid(row.instrument_id),
            bar: bar.map_err(|_| unreadable())?,
        })
    }
}

fn figures(
    [open, high, low, close]: [Decimal; 4],
    volume: Decimal,
) -> Result<BarFigures, BarError> {
    Ok(BarFigures {
        open: MarketPrice::new(open)?,
        high: MarketPrice::new(high)?,
        low: MarketPrice::new(low)?,
        close: MarketPrice::new(close)?,
        volume: MarketNumber::new(volume)?,
    })
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn row(interval: &str) -> BarRow {
        BarRow {
            instrument_id: Uuid::from_u128(0x01a2_95e5_e000_7000_8000_0000_000a_0001),
            interval: interval.to_owned(),
            starts_at: OffsetDateTime::UNIX_EPOCH,
            open: Decimal::from(2),
            high: Decimal::from(4),
            low: Decimal::from(1),
            close: Decimal::from(3),
            volume: Decimal::new(5, 1),
        }
    }

    #[test]
    fn a_bar_of_each_interval_round_trips_through_its_row_each_figure_in_its_place() {
        for interval in BarInterval::ALL {
            let given = InstrumentBar::try_from(row(interval.code())).unwrap();
            assert_eq!(given.bar.interval(), interval);
            let figures = given.bar.figures();
            let prices = [figures.open, figures.high, figures.low, figures.close];
            assert_eq!(
                prices.map(MarketPrice::decimal),
                [2, 4, 1, 3].map(Decimal::from)
            );
            assert_eq!(BarRow::from(given), row(interval.code()));
        }
    }

    #[test]
    fn a_row_that_is_no_bar_is_unreadable() {
        let broken: [fn(&mut BarRow); 7] = [
            |row| row.interval = "5m".to_owned(),
            |row| row.open = Decimal::ZERO,
            |row| row.high = Decimal::MAX,
            |row| row.low = Decimal::ZERO,
            |row| row.close = Decimal::ZERO,
            |row| row.volume = Decimal::NEGATIVE_ONE,
            |row| row.close = Decimal::from(5),
        ];
        for breaks in broken {
            let mut row = row("1h");
            breaks(&mut row);
            let error = InstrumentBar::try_from(row).unwrap_err();
            assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
        }
    }

    #[test]
    fn a_series_keeps_its_bars_and_a_value_its_type_refuses_is_unreadable() {
        let stored = SeriesRow {
            currency: "USD".to_owned(),
            weekly: false,
            starts_at: Some(OffsetDateTime::UNIX_EPOCH),
            open: Some(Decimal::from(2)),
            high: Some(Decimal::from(4)),
            low: Some(Decimal::from(1)),
            close: Some(Decimal::from(3)),
            volume: Some(Decimal::new(5, 1)),
        };
        let held = series(vec![stored.clone()], BarInterval::Hour)
            .unwrap()
            .unwrap();
        let its_bar = InstrumentBar::try_from(row("1h")).unwrap().bar;
        assert_eq!(
            (held.currency, held.bars),
            (Currency::USD, vec![its_bar.into()])
        );
        assert_eq!(held.interval, SeriesInterval::Kept(BarInterval::Hour));
        let of_weeks = SeriesRow {
            weekly: true,
            ..stored.clone()
        };
        let weeks = series(vec![of_weeks], BarInterval::Day).unwrap().unwrap();
        assert_eq!(weeks.interval, SeriesInterval::Week);

        let broken: [fn(&mut SeriesRow); 2] = [
            |row| row.currency = "dollar".to_owned(),
            |row| row.close = Some(Decimal::ZERO),
        ];
        for breaks in broken {
            let mut row = stored.clone();
            breaks(&mut row);
            let error = series(vec![row], BarInterval::Hour).unwrap_err();
            assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
        }
    }

    #[test]
    fn a_coverage_keeps_its_two_ends_and_one_of_an_unknown_interval_is_unreadable() {
        let row = CoverageRow {
            instrument_id: Uuid::nil(),
            interval: "1m".to_owned(),
            oldest: OffsetDateTime::UNIX_EPOCH,
            newest: OffsetDateTime::UNIX_EPOCH + time::Duration::HOUR,
        };
        let ends = StoredBars {
            oldest: row.oldest,
            newest: row.newest,
        };
        let read = StoredCoverage::try_from(row.clone()).unwrap();
        assert_eq!((read.interval, read.stored), (BarInterval::Minute, ends));
        let interval = "5m".to_owned();
        let error = StoredCoverage::try_from(CoverageRow { interval, ..row }).unwrap_err();
        assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
    }
}
