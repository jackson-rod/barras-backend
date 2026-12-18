//! `RateStore` on `barras.fx_rates`. Each method is one statement, or none: the rates of a run
//! are written in one upsert of arrays, keyed by currency and day, and a run with no rate runs no
//! statement. One upsert takes each currency and day once, as a job hands them: a key given twice
//! makes Postgres refuse the statement, which answers as an outage. The rates in force of every
//! day and currency asked for are one read, each a step back in the table's primary key.

use async_trait::async_trait;
use barras_indicators::domain::errors::IndicatorsError;
use barras_indicators::domain::in_force::RateInForce;
use barras_indicators::domain::rate::{CopPerUnit, Rate, RateSource};
use barras_indicators::ports::RateStore;
use barras_kernel::Currency;
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::{Date, OffsetDateTime};

use super::{StoreError, database};
use crate::Pools;

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "fx_rates";

/// The pesos one unit of each currency is worth, day by day.
#[derive(Debug, Clone)]
pub struct RateRepository {
    /// For the writes, and the read of a day's row, which may follow a write a minute before.
    primary: PgPool,
    /// For the rates in force, which no write of the same caller precedes.
    read: PgPool,
}

impl RateRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            primary: pools.primary().clone(),
            read: pools.read().clone(),
        }
    }
}

#[async_trait]
impl RateStore for RateRepository {
    async fn upsert(
        &self,
        rates: &[Rate],
        fetched_at: OffsetDateTime,
    ) -> Result<(), IndicatorsError> {
        if rates.is_empty() {
            return Ok(());
        }
        let mut currencies = Vec::with_capacity(rates.len());
        let mut days = Vec::with_capacity(rates.len());
        let mut values = Vec::with_capacity(rates.len());
        let mut sources = Vec::with_capacity(rates.len());
        for row in rates.iter().copied().map(RateRow::from) {
            currencies.push(row.currency);
            days.push(row.valid_on);
            values.push(row.cop_per_unit);
            sources.push(row.source);
        }
        sqlx::query!(
            "INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at)
             SELECT given.currency, given.valid_on, given.cop_per_unit, given.source,
                    $5::timestamptz
             FROM UNNEST($1::text[], $2::date[], $3::numeric[], $4::text[])
                  AS given (currency, valid_on, cop_per_unit, source)
             ON CONFLICT (currency, valid_on) DO UPDATE
             SET cop_per_unit = excluded.cop_per_unit,
                 source = excluded.source,
                 fetched_at = excluded.fetched_at",
            &currencies,
            &days,
            &values,
            &sources,
            fetched_at,
        )
        .execute(&self.primary)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn rate_on(
        &self,
        currency: Currency,
        day: Date,
    ) -> Result<Option<Rate>, IndicatorsError> {
        let row = sqlx::query_as!(
            RateRow,
            "SELECT currency, valid_on, cop_per_unit, source
             FROM barras.fx_rates
             WHERE currency = $1 AND valid_on = $2",
            currency.as_str(),
            day,
        )
        .fetch_optional(&self.primary)
        .await
        .map_err(database)?;
        row.map(Rate::try_from).transpose()
    }

    async fn in_force(
        &self,
        days: &[Date],
        currencies: &[Currency],
    ) -> Result<Vec<RateInForce>, IndicatorsError> {
        let currencies: Vec<&str> = currencies.iter().map(Currency::as_str).collect();
        // Every day crossed with every currency, each pair with its latest row at or before the
        // day, or none; ordered as the days and the currencies were given, as `pick` answers.
        let records = sqlx::query!(
            r#"SELECT given_day.day AS "day!",
                      latest.currency AS "currency!",
                      latest.valid_on AS "valid_on!",
                      latest.cop_per_unit AS "cop_per_unit!",
                      latest.source AS "source!"
               FROM UNNEST($1::date[]) WITH ORDINALITY AS given_day (day, day_order)
               CROSS JOIN UNNEST($2::text[]) WITH ORDINALITY
                    AS given_currency (currency, currency_order)
               CROSS JOIN LATERAL (
                   SELECT rate.currency, rate.valid_on, rate.cop_per_unit, rate.source
                   FROM barras.fx_rates AS rate
                   WHERE rate.currency = given_currency.currency
                     AND rate.valid_on <= given_day.day
                   ORDER BY rate.valid_on DESC
                   LIMIT 1
               ) AS latest
               ORDER BY given_day.day_order, given_currency.currency_order"#,
            days,
            &currencies as &[&str],
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        records
            .into_iter()
            .map(|record| {
                let rate = Rate::try_from(RateRow {
                    currency: record.currency,
                    valid_on: record.valid_on,
                    cop_per_unit: record.cop_per_unit,
                    source: record.source,
                })?;
                Ok(RateInForce {
                    day: record.day,
                    currency: rate.currency,
                    valid_on: rate.valid_on,
                    cop_per_unit: rate.cop_per_unit,
                    source: rate.source,
                })
            })
            .collect()
    }
}

/// A row of `barras.fx_rates`, without `fetched_at`, which no rate holds.
#[derive(Debug, PartialEq)]
struct RateRow {
    currency: String,
    valid_on: Date,
    cop_per_unit: Decimal,
    source: String,
}

impl From<Rate> for RateRow {
    fn from(rate: Rate) -> Self {
        Self {
            currency: rate.currency.as_str().to_owned(),
            valid_on: rate.valid_on,
            cop_per_unit: rate.cop_per_unit.value(),
            source: rate.source.code().to_owned(),
        }
    }
}

impl TryFrom<RateRow> for Rate {
    type Error = IndicatorsError;

    fn try_from(row: RateRow) -> Result<Self, Self::Error> {
        let unreadable = || StoreError::Unreadable { table: TABLE };
        Ok(Self {
            currency: Currency::new(&row.currency).map_err(|_| unreadable())?,
            valid_on: row.valid_on,
            cop_per_unit: CopPerUnit::new(row.cop_per_unit).map_err(|_| unreadable())?,
            source: RateSource::from_code(&row.source).map_err(|_| unreadable())?,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::Month;

    use super::*;

    fn rate(source: RateSource) -> Rate {
        Rate {
            currency: Currency::EUR,
            valid_on: Date::from_calendar_date(2026, Month::December, 18).unwrap(),
            cop_per_unit: CopPerUnit::new(Decimal::new(3_706_386_535, 6)).unwrap(),
            source,
        }
    }

    #[test]
    fn a_rate_of_each_source_round_trips_through_its_row() {
        for source in RateSource::ALL {
            let row = RateRow::from(rate(source));
            assert_eq!(row.source, source.code());
            assert_eq!(Rate::try_from(row).unwrap(), rate(source));
        }
    }

    #[test]
    fn a_row_round_trips_through_its_rate() {
        let row = RateRow {
            currency: "VES".to_owned(),
            valid_on: Date::from_calendar_date(2026, Month::December, 18).unwrap(),
            cop_per_unit: Decimal::new(3_677_231, 6),
            source: "open_er_api".to_owned(),
        };
        let rate = Rate::try_from(row).unwrap();
        assert_eq!(
            RateRow::from(rate),
            RateRow {
                currency: "VES".to_owned(),
                valid_on: Date::from_calendar_date(2026, Month::December, 18).unwrap(),
                cop_per_unit: Decimal::new(3_677_231, 6),
                source: "open_er_api".to_owned(),
            }
        );
    }

    #[test]
    fn a_value_with_the_columns_trailing_zeros_reads_as_the_rate() {
        let mut row = RateRow::from(rate(RateSource::OpenErApi));
        row.cop_per_unit = Decimal::new(3_459_430_000, 6);
        let read = Rate::try_from(row).unwrap();
        assert_eq!(read.cop_per_unit.value().to_string(), "3459.43");
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut RateRow); 7] = [
            |row| row.currency = "eur".to_owned(),
            |row| row.currency = "EURO".to_owned(),
            |row| row.cop_per_unit = Decimal::ZERO,
            |row| row.cop_per_unit = Decimal::new(-1, 0),
            |row| row.cop_per_unit = Decimal::new(1, 7),
            |row| row.cop_per_unit = Decimal::new(100_000_000_000_000, 0),
            |row| row.source = "bcv".to_owned(),
        ];
        for breaks in broken {
            let mut row = RateRow::from(rate(RateSource::DatosGovCo));
            breaks(&mut row);
            let error = Rate::try_from(row).unwrap_err();
            assert_eq!(error.code(), "INDICATORS_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            assert_eq!(
                cause.as_deref(),
                Some("a row of barras.fx_rates cannot be read")
            );
        }
    }
}
