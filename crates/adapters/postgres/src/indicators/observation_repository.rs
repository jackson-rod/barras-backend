//! `ObservationStore` on `barras.indicator_observations`. Each method is one statement, or none: the
//! months of a run are written in one upsert of arrays, and a run with no month runs no statement.
//! A month given twice makes Postgres refuse the statement, which answers as an outage.

use async_trait::async_trait;
use barras_indicators::domain::errors::IndicatorsError;
use barras_indicators::domain::observation::{LatestFigures, Observation};
use barras_indicators::domain::percent::Percent;
use barras_indicators::domain::period::Period;
use barras_indicators::domain::series::Series;
use barras_indicators::ports::ObservationStore;
use barras_kernel::fixed_code::{self, FixedCode as _};
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::{Date, OffsetDateTime};

use super::{StoreError, database};
use crate::Pools;

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "indicator_observations";

/// The value of each official figure, month by month.
#[derive(Debug, Clone)]
pub struct ObservationRepository {
    /// For the writes, and for whether a series has a month, which follows the write of the run
    /// before.
    primary: PgPool,
    /// For what the app reads.
    read: PgPool,
}

impl ObservationRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            primary: pools.primary().clone(),
            read: pools.read().clone(),
        }
    }
}

#[async_trait]
impl ObservationStore for ObservationRepository {
    async fn holds(&self, series: Series) -> Result<bool, IndicatorsError> {
        sqlx::query_scalar!(
            r#"SELECT EXISTS (
                   SELECT FROM barras.indicator_observations WHERE series_code = $1
               ) AS "holds!""#,
            series.code(),
        )
        .fetch_one(&self.primary)
        .await
        .map_err(database)
    }

    async fn upsert(
        &self,
        series: Series,
        observations: &[Observation],
        fetched_at: OffsetDateTime,
    ) -> Result<(), IndicatorsError> {
        if observations.is_empty() {
            return Ok(());
        }
        let (periods, values): (Vec<_>, Vec<_>) = observations
            .iter()
            .copied()
            .map(ObservationRow::from)
            .map(|row| (row.period, row.value))
            .unzip();
        sqlx::query!(
            "INSERT INTO barras.indicator_observations (series_code, period, value, fetched_at)
             SELECT $1, given.period, given.value, $4
             FROM UNNEST($2::date[], $3::numeric[]) AS given (period, value)
             ON CONFLICT (series_code, period) DO UPDATE
             SET value = excluded.value,
                 fetched_at = excluded.fetched_at",
            series.code(),
            &periods,
            &values,
            fetched_at,
        )
        .execute(&self.primary)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn latest(&self) -> Result<Vec<LatestFigures>, IndicatorsError> {
        // One step in the primary key for each series, and one more for the month before.
        let records = sqlx::query!(
            r#"SELECT series.code, latest.period, latest.value, previous.value AS "previous?"
               FROM barras.indicator_series AS series
               CROSS JOIN LATERAL (
                   SELECT month.period, month.value
                   FROM barras.indicator_observations AS month
                   WHERE month.series_code = series.code
                   ORDER BY month.period DESC
                   LIMIT 1
               ) AS latest
               LEFT JOIN barras.indicator_observations AS previous
                      ON previous.series_code = series.code
                     AND previous.period = (latest.period - interval '1 month')::date"#,
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        records
            .into_iter()
            .map(|record| {
                let latest = Observation::try_from(ObservationRow {
                    period: record.period,
                    value: record.value,
                })?;
                let previous = record.previous.map(|value| {
                    Observation::try_from(ObservationRow {
                        period: latest.period.back(1).first_day(),
                        value,
                    })
                });
                Ok(LatestFigures {
                    series: fixed_code::read(&record.code).map_err(|_| unreadable())?,
                    latest,
                    previous: previous.transpose()?,
                })
            })
            .collect()
    }

    async fn newest(
        &self,
        series: Series,
        before: Option<Period>,
        limit: u32,
    ) -> Result<Vec<Observation>, IndicatorsError> {
        let rows = sqlx::query_as!(
            ObservationRow,
            "SELECT period, value
             FROM barras.indicator_observations
             WHERE series_code = $1 AND ($2::date IS NULL OR period < $2)
             ORDER BY period DESC
             LIMIT $3",
            series.code(),
            before.map(Period::first_day),
            i64::from(limit),
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        rows.into_iter().map(Observation::try_from).collect()
    }
}

/// A row of `barras.indicator_observations`, without its series, which every statement names, nor
/// `fetched_at`, which no observation holds.
#[derive(Debug, Clone, PartialEq)]
struct ObservationRow {
    period: Date,
    value: Decimal,
}

impl From<Observation> for ObservationRow {
    fn from(observation: Observation) -> Self {
        Self {
            period: observation.period.first_day(),
            value: observation.value.value(),
        }
    }
}

impl TryFrom<ObservationRow> for Observation {
    type Error = IndicatorsError;

    fn try_from(row: ObservationRow) -> Result<Self, Self::Error> {
        Ok(Self {
            period: Period::from_first_day(row.period).map_err(|_| unreadable())?,
            value: Percent::new(row.value).map_err(|_| unreadable())?,
        })
    }
}

fn unreadable() -> StoreError {
    StoreError::Unreadable { table: TABLE }
}

#[cfg(test)]
mod tests {
    use barras_indicators::testing::observation;
    use barras_kernel::AppError;

    use super::*;

    #[test]
    fn a_month_round_trips_through_its_row_and_a_row_through_its_month() {
        for value in ["6.62", "-0.40", "1000.00"] {
            let month = observation("2026-11", value);
            let row = ObservationRow::from(month);
            assert_eq!(Observation::try_from(row.clone()).unwrap(), month);
            assert_eq!(ObservationRow::from(month), row);
        }
    }

    #[test]
    fn a_row_of_no_month_or_no_percent_does_not_read() {
        let row = ObservationRow::from(observation("2026-11", "6.62"));
        for refused in [
            ObservationRow {
                period: row.period.next_day().unwrap(),
                ..row
            },
            ObservationRow {
                value: Decimal::new(100_001, 2),
                ..row
            },
        ] {
            let error = Observation::try_from(refused).unwrap_err();
            assert_eq!(error.code(), IndicatorsError::UNAVAILABLE);
        }
    }
}
