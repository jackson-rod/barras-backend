//! What a person earned and spent over some days, added up from `barras.transactions` (BAR-43 spec
//! §3.5; BAR-44 plan R7, R8), and the day it is in a time zone. Postgres alone knows the zones, so
//! no build of the app can disagree with it on when a month starts.

use async_trait::async_trait;
use barras_capital::domain::cash_flow::{CategorySum, DaysInZone};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::figure::Figure;
use barras_capital::ports::CashFlowStore;
use barras_kernel::{Currency, TimeZone, UserId};
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::transaction_repository::{TABLE, category};
use super::{StoreError, database};
use crate::Pools;

/// The person's sums, on the read pool: like Home, a month is asked for again when something
/// changes.
#[derive(Debug, Clone)]
pub struct CapitalCashFlowRepository {
    pool: PgPool,
}

impl CapitalCashFlowRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.read().clone(),
        }
    }
}

#[async_trait]
impl CashFlowStore for CapitalCashFlowRepository {
    async fn day_in(&self, zone: &TimeZone, at: OffsetDateTime) -> Result<Date, CapitalError> {
        sqlx::query_scalar!(
            r#"SELECT ($1::timestamptz AT TIME ZONE $2::text)::date AS "day!""#,
            at,
            zone.as_str(),
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)
    }

    async fn sums(
        &self,
        user: UserId,
        days: &DaysInZone,
    ) -> Result<Vec<CategorySum>, CapitalError> {
        // The two ends become instants before anything is compared, so that the comparison is a
        // range of the index. The day of a sum is Bogotá's whatever the zone: a rate is of one.
        let rows = sqlx::query_as!(
            SumRow,
            r#"SELECT t.kind, t.category_code, t.category_id, a.currency,
                      (t.occurred_at AT TIME ZONE 'America/Bogota')::date AS "day!",
                      sum(t.amount) AS "amount!"
               FROM barras.transactions t
               JOIN barras.accounts a ON a.id = t.account_id
               WHERE t.user_id = $1
                 AND t.occurred_at >= ($2::date)::timestamp AT TIME ZONE $4::text
                 AND t.occurred_at < ($3::date + 1)::timestamp AT TIME ZONE $4::text
               GROUP BY t.kind, t.category_code, t.category_id, a.currency, 5
               ORDER BY t.kind, t.category_code, t.category_id, a.currency, 5"#,
            user.as_uuid(),
            days.first,
            days.last,
            days.zone.as_str(),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter().map(CategorySum::try_from).collect()
    }
}

/// A group of rows of `barras.transactions`, with the currency of their accounts.
struct SumRow {
    kind: String,
    category_code: Option<String>,
    category_id: Option<Uuid>,
    currency: String,
    day: Date,
    amount: Decimal,
}

impl TryFrom<SumRow> for CategorySum {
    type Error = CapitalError;

    fn try_from(row: SumRow) -> Result<Self, Self::Error> {
        let unreadable = |table| StoreError::Unreadable { table };
        Ok(Self {
            category: category(&row.kind, row.category_code.as_deref(), row.category_id)?,
            currency: Currency::new(&row.currency).map_err(|_| unreadable("accounts"))?,
            day: row.day,
            amount: Figure::of_sum(row.amount).map_err(|_| unreadable(TABLE))?,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::macros::date;

    use super::*;

    /// Leaves a row with a value its type refuses.
    type Breaks = fn(&mut SumRow);

    fn row() -> SumRow {
        SumRow {
            kind: "expense".to_owned(),
            category_code: Some("groceries".to_owned()),
            category_id: None,
            currency: "COP".to_owned(),
            day: date!(2026 - 12 - 31),
            amount: Decimal::new(1_250, 2),
        }
    }

    #[test]
    fn a_group_reads_as_its_sum() {
        let sum = CategorySum::try_from(row()).unwrap();
        assert_eq!(
            (sum.currency, sum.day, sum.amount.amount()),
            (Currency::COP, date!(2026 - 12 - 31), Decimal::new(1_250, 2))
        );
        assert_eq!(
            sum.category,
            category("expense", Some("groceries"), None).unwrap()
        );
    }

    #[test]
    fn a_group_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [(Breaks, &str); 3] = [
            (|row| row.category_code = None, "transactions"),
            (|row| row.currency = "pesos".to_owned(), "accounts"),
            (|row| row.amount = Decimal::new(1, 3), "transactions"),
        ];
        for (breaks, table) in broken {
            let mut row = row();
            breaks(&mut row);
            let error = CategorySum::try_from(row).unwrap_err();
            assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            let expected = format!("a row of barras.{table} cannot be read");
            assert_eq!(cause, Some(expected));
        }
    }
}
