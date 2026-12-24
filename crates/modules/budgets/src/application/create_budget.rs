//! `CreateBudget`: a limit on what a person spends in a month or a week (BAR-43 spec §3.6; BAR-45
//! plan R5, R6).

use std::sync::Arc;

use barras_kernel::{Clock, Currency, UserId};

use crate::domain::budget::{BudgetCategory, BudgetId, NewBudget};
use crate::domain::errors::BudgetsError;
use crate::domain::limit::Limit;
use crate::domain::period::Period;
use crate::domain::progress::MeasuredBudget;
use crate::ports::{BudgetStore, ExpenseCategories, Spending};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreateBudgetInput {
    pub user: UserId,
    /// `None` for all expenses together.
    pub category: Option<BudgetCategory>,
    pub period: Period,
    pub limit: Limit,
    pub currency: Currency,
}

/// Creates the budget and answers it with its progress.
pub struct CreateBudget {
    pub budgets: Arc<dyn BudgetStore>,
    pub categories: Arc<dyn ExpenseCategories>,
    pub spending: Arc<dyn Spending>,
    pub clock: Arc<dyn Clock>,
}

impl CreateBudget {
    pub async fn execute(&self, input: CreateBudgetInput) -> Result<MeasuredBudget, BudgetsError> {
        if let Some(BudgetCategory::Own(id)) = input.category
            && !self.categories.takes_budget(input.user, id).await?
        {
            return Err(BudgetsError::CategoryNotFound);
        }
        // Before the write, so that an outage of it leaves no budget behind an error.
        let spending = self.spending.current(input.user).await?;
        let new = NewBudget {
            id: BudgetId::generate(),
            category: input.category,
            period: input.period,
            limit: input.limit,
            currency: input.currency,
        };
        let at = self.clock.now();
        let budget = self.budgets.create(input.user, new, at).await?;
        Ok(MeasuredBudget::of(budget, &spending))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::{assert_code, create, hundred};
    use crate::domain::budget::CategoryId;
    use crate::domain::spending::tests::{DINING, GROCERIES, figure, spent};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_new_budget_answers_with_its_progress_and_is_kept() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.spending.change(user, |spending| {
            spending.month.converted = vec![spent(Currency::COP, &[(GROCERIES, "25.00")])];
        });
        let input = hundred(user, Some(GROCERIES), Period::Month);

        let made = create(&fakes, input).await;

        let progress = made.progress.clone().unwrap();
        assert_eq!(
            (progress.spent, progress.remaining, progress.percent),
            (figure("25.00"), figure("75.00"), figure("25.00"))
        );
        let kept = (made.budget.category, made.budget.period, made.budget.limit);
        assert_eq!(kept, (input.category, input.period, input.limit));
        assert_eq!(made.budget.created_at, fakes.clock.now());
        let listed = fakes.list_budgets().execute(user).await.unwrap();
        assert_eq!(listed.budgets, vec![made]);
    }

    #[tokio::test]
    async fn one_budget_per_category_and_period_the_total_s_included() {
        let fakes = Fakes::default();
        let (user, other) = (UserId::generate(), UserId::generate());
        for category in [None, Some(GROCERIES), Some(DINING)] {
            for period in [Period::Month, Period::Week] {
                let input = hundred(user, category, period);
                create(&fakes, input).await;
                let again = fakes.create_budget().execute(input).await;
                assert_code(again, BudgetsError::BUDGET_EXISTS);
                create(&fakes, hundred(other, category, period)).await;
            }
        }
    }

    #[tokio::test]
    async fn an_own_category_takes_a_budget_when_it_is_the_person_s() {
        let fakes = Fakes::default();
        let (ana, bea) = (UserId::generate(), UserId::generate());
        let pets = CategoryId::generate();
        fakes.categories.add(ana, pets);
        let on_pets = |user| hundred(user, Some(BudgetCategory::Own(pets)), Period::Month);

        let theirs = fakes.create_budget().execute(on_pets(bea)).await;
        assert_code(theirs, BudgetsError::CATEGORY_NOT_FOUND);
        create(&fakes, on_pets(ana)).await;
    }

    #[tokio::test]
    async fn an_outage_of_any_port_leaves_no_budget() {
        let downs: [fn(&Fakes, bool); 3] = [
            |fakes, down| fakes.budgets.outage.set(down),
            |fakes, down| fakes.categories.outage.set(down),
            |fakes, down| fakes.spending.outage.set(down),
        ];
        for down in downs {
            let fakes = Fakes::default();
            let user = UserId::generate();
            let pets = CategoryId::generate();
            fakes.categories.add(user, pets);
            let input = hundred(user, Some(BudgetCategory::Own(pets)), Period::Month);
            down(&fakes, true);
            let refused = fakes.create_budget().execute(input).await;
            assert_code(refused, BudgetsError::UNAVAILABLE);
            down(&fakes, false);
            let listed = fakes.list_budgets().execute(user).await.unwrap();
            assert_eq!(listed.budgets, vec![]);
        }
    }
}
