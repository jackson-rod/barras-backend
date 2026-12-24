//! `BankRateStore` on `barras.bank_rates`. Each method is one statement, or none: the rates of a run
//! are written in one upsert of arrays, and a run with no rate runs no statement. A bank, product and
//! cut given twice makes Postgres refuse the statement, which answers as an outage.

use async_trait::async_trait;
use barras_indicators::domain::bank_rate::{AnnualRate, BankProduct, BankRate};
use barras_indicators::domain::errors::IndicatorsError;
use barras_indicators::ports::BankRateStore;
use barras_kernel::fixed_code::{self, FixedCode as _};
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::Date;

use super::{StoreError, database};
use crate::Pools;

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "bank_rates";

/// What each bank paid for its savings and its CDTs, cut by cut.
#[derive(Debug, Clone)]
pub struct BankRateRepository {
    /// For the writes.
    primary: PgPool,
    /// For what the app reads.
    read: PgPool,
}

impl BankRateRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            primary: pools.primary().clone(),
            read: pools.read().clone(),
        }
    }
}

#[async_trait]
impl BankRateStore for BankRateRepository {
    async fn upsert(&self, rates: &[BankRate]) -> Result<(), IndicatorsError> {
        if rates.is_empty() {
            return Ok(());
        }
        let mut institutions = Vec::with_capacity(rates.len());
        let mut products = Vec::with_capacity(rates.len());
        let mut min_days = Vec::with_capacity(rates.len());
        let mut max_days = Vec::with_capacity(rates.len());
        let mut cuts = Vec::with_capacity(rates.len());
        let mut values = Vec::with_capacity(rates.len());
        for rate in rates {
            let row = BankRateRow::try_from(*rate)?;
            institutions.push(row.institution);
            products.push(row.product);
            min_days.push(row.min_days);
            max_days.push(row.max_days);
            cuts.push(row.cut_date);
            values.push(row.rate);
        }
        sqlx::query!(
            "INSERT INTO barras.bank_rates
                 (institution, product, min_days, max_days, cut_date, rate)
             SELECT given.institution, given.product, given.min_days, given.max_days,
                    given.cut_date, given.rate
             FROM UNNEST($1::text[], $2::text[], $3::smallint[], $4::smallint[], $5::date[],
                         $6::numeric[])
                  AS given (institution, product, min_days, max_days, cut_date, rate)
             ON CONFLICT (institution, product, cut_date, min_days) DO UPDATE
             SET max_days = excluded.max_days,
                 rate = excluded.rate",
            &institutions,
            &products,
            &min_days,
            &max_days as &[Option<i16>],
            &cuts,
            &values,
        )
        .execute(&self.primary)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn latest(&self, oldest: Date) -> Result<Vec<BankRate>, IndicatorsError> {
        let rows = sqlx::query_as!(
            BankRateRow,
            "SELECT rate.institution, rate.product, rate.min_days, rate.max_days, rate.cut_date,
                    rate.rate
             FROM (
                 SELECT institution, product, max(cut_date) AS cut_date
                 FROM barras.bank_rates
                 WHERE cut_date >= $1
                 GROUP BY institution, product
             ) AS latest
             JOIN barras.bank_rates AS rate USING (institution, product, cut_date)",
            oldest,
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        rows.into_iter().map(BankRate::try_from).collect()
    }

    async fn prune(&self, before: Date) -> Result<u64, IndicatorsError> {
        let deleted = sqlx::query!("DELETE FROM barras.bank_rates WHERE cut_date < $1", before)
            .execute(&self.primary)
            .await
            .map_err(database)?;
        Ok(deleted.rows_affected())
    }
}

/// A row of `barras.bank_rates`.
#[derive(Debug, Clone, PartialEq)]
struct BankRateRow {
    institution: String,
    product: String,
    min_days: i16,
    max_days: Option<i16>,
    cut_date: Date,
    rate: Decimal,
}

impl TryFrom<BankRate> for BankRateRow {
    type Error = IndicatorsError;

    fn try_from(rate: BankRate) -> Result<Self, Self::Error> {
        // No term reaches the 32,768 days that a smallint does not hold.
        let days = |days: u16| i16::try_from(days).map_err(|_| unreadable());
        Ok(Self {
            institution: rate.institution.code().to_owned(),
            product: rate.product.code().to_owned(),
            min_days: days(rate.product.min_days())?,
            max_days: rate.product.max_days().map(days).transpose()?,
            cut_date: rate.cut_date,
            rate: rate.rate.value(),
        })
    }
}

/// The longest term is that of the product the shortest names, so the row's is not read.
impl TryFrom<BankRateRow> for BankRate {
    type Error = IndicatorsError;

    fn try_from(row: BankRateRow) -> Result<Self, Self::Error> {
        let min_days = u16::try_from(row.min_days).map_err(|_| unreadable())?;
        Ok(Self {
            institution: fixed_code::read(&row.institution).map_err(|_| unreadable())?,
            product: BankProduct::from_code(&row.product, min_days).map_err(|_| unreadable())?,
            cut_date: row.cut_date,
            rate: AnnualRate::new(row.rate).map_err(|_| unreadable())?,
        })
    }
}

fn unreadable() -> StoreError {
    StoreError::Unreadable { table: TABLE }
}

#[cfg(test)]
mod tests {
    use barras_indicators::domain::bank_rate::CDT_TERMS;
    use barras_kernel::{AppError, Institution};
    use time::Month;

    use super::*;

    fn rate(product: BankProduct) -> BankRate {
        BankRate {
            institution: Institution::LuloBank,
            product,
            cut_date: Date::from_calendar_date(2026, Month::December, 21).unwrap(),
            rate: AnnualRate::new(Decimal::new(925, 2)).unwrap(),
        }
    }

    #[test]
    fn a_rate_of_each_product_round_trips_through_its_row() {
        let terms = CDT_TERMS.map(BankProduct::Cdt);
        for product in terms.into_iter().chain([BankProduct::Savings]) {
            let row = BankRateRow::try_from(rate(product)).unwrap();
            assert_eq!(
                row.max_days.map(i16::unsigned_abs),
                product.max_days(),
                "{product:?}"
            );
            assert_eq!(BankRate::try_from(row).unwrap(), rate(product));
        }
    }

    #[test]
    fn a_row_round_trips_through_its_rate() {
        let row = BankRateRow {
            institution: "nu".to_owned(),
            product: "cdt".to_owned(),
            min_days: 31,
            max_days: Some(44),
            cut_date: Date::from_calendar_date(2026, Month::December, 21).unwrap(),
            rate: Decimal::new(1050, 2),
        };
        let read = BankRate::try_from(row.clone()).unwrap();
        assert_eq!(BankRateRow::try_from(read).unwrap(), row);
    }

    #[test]
    fn a_row_the_domain_refuses_does_not_read() {
        let row = BankRateRow::try_from(rate(BankProduct::Savings)).unwrap();
        for refused in [
            BankRateRow {
                institution: "a bank".to_owned(),
                ..row.clone()
            },
            BankRateRow {
                min_days: 46,
                ..row.clone()
            },
            BankRateRow {
                min_days: -1,
                ..row.clone()
            },
            BankRateRow {
                rate: Decimal::ZERO,
                ..row
            },
        ] {
            let error = BankRate::try_from(refused).unwrap_err();
            assert_eq!(error.code(), IndicatorsError::UNAVAILABLE);
        }
    }
}
