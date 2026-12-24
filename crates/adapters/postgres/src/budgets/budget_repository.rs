//! `BudgetStore` over `barras.budgets` (BAR-43 spec §3.6; BAR-45 plan R5, R7). Every statement names
//! the person's id beside the budget's, so that no person reaches another's.

use async_trait::async_trait;
use barras_budgets::domain::budget::{
    Budget, BudgetCategory, BudgetChange, BudgetId, CategoryId, NewBudget,
};
use barras_budgets::domain::errors::BudgetsError;
use barras_budgets::domain::limit::Limit;
use barras_budgets::ports::BudgetStore;
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{Currency, UserId};
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{StoreError, database};
use crate::Pools;
use crate::person_lock::hold_person;

/// The person's budgets, on the primary pool.
#[derive(Debug, Clone)]
pub struct BudgetRepository {
    pool: PgPool,
}

impl BudgetRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl BudgetStore for BudgetRepository {
    async fn list(&self, user: UserId) -> Result<Vec<Budget>, BudgetsError> {
        let rows = sqlx::query_as!(
            BudgetRow,
            "SELECT id, category_code, category_id, period, amount, currency, created_at, \
                    updated_at \
             FROM barras.budgets \
             WHERE user_id = $1 \
             ORDER BY created_at, id",
            user.as_uuid(),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter().map(Budget::try_from).collect()
    }

    async fn create(
        &self,
        user: UserId,
        new: NewBudget,
        at: OffsetDateTime,
    ) -> Result<Budget, BudgetsError> {
        let mut step = self.pool.begin().await.map_err(database)?;
        // Before the insert, whose two references would hold the category and the person in an
        // order of their own, and the purge the other way round.
        if !hold_person(&mut step, user).await.map_err(database)? {
            return Err(StoreError::PersonGone.into());
        }
        let row = BudgetRow::from(new.open(at));
        // Nothing is written when there is one already, and no refusal reaches Postgres's own log.
        let stored = sqlx::query_as!(
            BudgetRow,
            "INSERT INTO barras.budgets \
                 (id, user_id, category_code, category_id, period, amount, currency, created_at, \
                  updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
             ON CONFLICT (user_id, period, category_code, category_id) DO NOTHING \
             RETURNING id, category_code, category_id, period, amount, currency, created_at, \
                       updated_at",
            row.id,
            user.as_uuid(),
            row.category_code,
            row.category_id,
            row.period,
            row.amount,
            row.currency,
            row.created_at,
            row.updated_at,
        )
        .fetch_optional(&mut *step)
        .await
        .map_err(database)?
        .ok_or(BudgetsError::BudgetExists)?;
        step.commit().await.map_err(database)?;
        // The row as stored, so that the answer is what the next list reads.
        stored.try_into()
    }

    async fn update(
        &self,
        user: UserId,
        id: BudgetId,
        change: BudgetChange,
        at: OffsetDateTime,
    ) -> Result<Budget, BudgetsError> {
        sqlx::query_as!(
            BudgetRow,
            "UPDATE barras.budgets SET amount = $3, currency = $4, updated_at = $5 \
             WHERE id = $1 AND user_id = $2 \
             RETURNING id, category_code, category_id, period, amount, currency, created_at, \
                       updated_at",
            id.as_uuid(),
            user.as_uuid(),
            change.limit.amount(),
            change.currency.as_str(),
            at,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(database)?
        .ok_or(BudgetsError::BudgetNotFound)?
        .try_into()
    }

    async fn delete(&self, user: UserId, id: BudgetId) -> Result<(), BudgetsError> {
        let deleted = sqlx::query!(
            "DELETE FROM barras.budgets WHERE id = $1 AND user_id = $2",
            id.as_uuid(),
            user.as_uuid(),
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        if deleted.rows_affected() == 0 {
            return Err(BudgetsError::BudgetNotFound);
        }
        Ok(())
    }
}

/// A row of `barras.budgets`, without its person.
struct BudgetRow {
    id: Uuid,
    category_code: Option<String>,
    category_id: Option<Uuid>,
    period: String,
    amount: Decimal,
    currency: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

impl From<Budget> for BudgetRow {
    fn from(budget: Budget) -> Self {
        let (category_code, category_id) = match budget.category {
            Some(BudgetCategory::Default(category)) => (Some(category.code().to_owned()), None),
            Some(BudgetCategory::Own(id)) => (None, Some(id.as_uuid())),
            None => (None, None),
        };
        Self {
            id: budget.id.as_uuid(),
            category_code,
            category_id,
            period: budget.period.code().to_owned(),
            amount: budget.limit.amount(),
            currency: budget.currency.as_str().to_owned(),
            created_at: budget.created_at,
            updated_at: budget.updated_at,
        }
    }
}

impl TryFrom<BudgetRow> for Budget {
    type Error = BudgetsError;

    fn try_from(row: BudgetRow) -> Result<Self, Self::Error> {
        let category = match (row.category_code.as_deref(), row.category_id) {
            (Some(code), None) => {
                let category = fixed_code::read(code).map_err(|_| StoreError::Unreadable)?;
                Some(BudgetCategory::Default(category))
            }
            (None, Some(id)) => Some(BudgetCategory::Own(CategoryId::from_uuid(id))),
            (None, None) => None,
            (Some(_), Some(_)) => return Err(StoreError::Unreadable.into()),
        };
        Ok(Self {
            id: BudgetId::from_uuid(row.id),
            category,
            period: fixed_code::read(&row.period).map_err(|_| StoreError::Unreadable)?,
            limit: Limit::new(row.amount).map_err(|_| StoreError::Unreadable)?,
            currency: Currency::new(&row.currency).map_err(|_| StoreError::Unreadable)?,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_budgets::domain::period::Period;
    use barras_kernel::{AppError as _, ExpenseCategory};
    use time::macros::datetime;

    use super::*;

    /// Leaves a row with a value its type refuses.
    type Breaks = fn(&mut BudgetRow);

    fn budget(category: Option<BudgetCategory>, period: Period) -> Budget {
        let new = NewBudget {
            id: BudgetId::generate(),
            category,
            period,
            limit: Limit::new(Decimal::new(12_345, 2)).unwrap(),
            currency: Currency::USD,
        };
        let mut budget = new.open(datetime!(2026-12-24 12:00 UTC));
        budget.updated_at = datetime!(2026-12-25 12:00 UTC);
        budget
    }

    #[test]
    fn a_budget_reads_back_as_it_was_written() {
        for category in [
            None,
            Some(BudgetCategory::Default(ExpenseCategory::Dining)),
            Some(BudgetCategory::Own(CategoryId::generate())),
        ] {
            for period in [Period::Month, Period::Week] {
                let budget = budget(category, period);
                let read = Budget::try_from(BudgetRow::from(budget.clone()));
                assert_eq!(read.unwrap(), budget);
            }
        }
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [Breaks; 5] = [
            |row| row.category_code = Some("salary".to_owned()),
            |row| row.category_id = Some(Uuid::now_v7()),
            |row| row.period = "year".to_owned(),
            |row| row.amount = Decimal::ZERO,
            |row| row.currency = "pesos".to_owned(),
        ];
        for breaks in broken {
            let category = BudgetCategory::Default(ExpenseCategory::Dining);
            let mut row = BudgetRow::from(budget(Some(category), Period::Month));
            breaks(&mut row);
            let error = Budget::try_from(row).unwrap_err();
            assert_eq!(error.code(), BudgetsError::UNAVAILABLE);
        }
    }
}
