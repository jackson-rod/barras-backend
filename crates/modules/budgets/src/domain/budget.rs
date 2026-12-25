//! `Budget`: a person's limit on what they spend in a month or a week (BAR-43 spec §3.6).

use barras_kernel::{Currency, ExpenseCategory, define_id};
use time::OffsetDateTime;

use crate::domain::limit::Limit;
use crate::domain::period::Period;

define_id!(
    /// Identifies a budget.
    BudgetId
);

define_id!(
    /// Identifies a category of a person's own, which capital keeps.
    CategoryId
);

/// A category of expenses every person has, or one of the person's own: never both (BAR-43 spec
/// §3.4). A budget on all expenses together has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BudgetCategory {
    Default(ExpenseCategory),
    Own(CategoryId),
}

/// A limit for each month or each week. A person has at most one per category and period, and one
/// per period on all their expenses, so its category names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budget {
    pub id: BudgetId,
    /// `None` for all expenses together. Fixed once the budget is created, as its period is.
    pub category: Option<BudgetCategory>,
    pub period: Period,
    pub limit: Limit,
    pub currency: Currency,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// A budget to create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBudget {
    pub id: BudgetId,
    pub category: Option<BudgetCategory>,
    pub period: Period,
    pub limit: Limit,
    pub currency: Currency,
}

/// What a person may change of a budget. It counts for the current period at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetChange {
    pub limit: Limit,
    pub currency: Currency,
}

impl NewBudget {
    /// The budget as it stands once created at `at`.
    pub fn open(self, at: OffsetDateTime) -> Budget {
        Budget {
            id: self.id,
            category: self.category,
            period: self.period,
            limit: self.limit,
            currency: self.currency,
            created_at: at,
            updated_at: at,
        }
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;
    use crate::domain::limit::tests::limit;

    #[test]
    fn a_new_budget_opens_as_it_was_asked_for() {
        let new = NewBudget {
            id: BudgetId::generate(),
            category: None,
            period: Period::Week,
            limit: limit("50.00"),
            currency: Currency::USD,
        };
        let at = datetime!(2026-12-24 12:00 UTC);
        let budget = new.clone().open(at);
        assert_eq!((budget.created_at, budget.updated_at), (at, at));
        let kept = NewBudget {
            id: budget.id,
            category: budget.category,
            period: budget.period,
            limit: budget.limit,
            currency: budget.currency,
        };
        assert_eq!(kept, new);
    }
}
