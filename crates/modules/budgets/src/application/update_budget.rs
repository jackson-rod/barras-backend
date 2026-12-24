//! `UpdateBudget`: a new limit for a budget, which counts for the current period at once (BAR-43
//! spec §3.6).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::budget::{BudgetChange, BudgetId};
use crate::domain::errors::BudgetsError;
use crate::domain::progress::MeasuredBudget;
use crate::ports::{BudgetStore, Spending};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateBudgetInput {
    pub user: UserId,
    pub id: BudgetId,
    pub change: BudgetChange,
}

/// Changes the budget's limit and currency, and answers it with its progress.
pub struct UpdateBudget {
    pub budgets: Arc<dyn BudgetStore>,
    pub spending: Arc<dyn Spending>,
    pub clock: Arc<dyn Clock>,
}

impl UpdateBudget {
    pub async fn execute(&self, input: UpdateBudgetInput) -> Result<MeasuredBudget, BudgetsError> {
        // Before the write, so that an outage of it changes nothing behind an error.
        let spending = self.spending.current(input.user).await?;
        let at = self.clock.now();
        let changed = self.budgets.update(input.user, input.id, input.change, at);
        Ok(MeasuredBudget::of(changed.await?, &spending))
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Currency;
    use time::Duration;

    use super::*;
    use crate::application::tests::{assert_code, create, hundred};
    use crate::domain::limit::tests::limit;
    use crate::domain::period::Period;
    use crate::domain::spending::tests::{GROCERIES, figure, spent};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn the_new_limit_and_currency_count_at_once_and_the_rest_stays() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.spending.change(user, |spending| {
            spending.month.converted = vec![
                spent(Currency::COP, &[(GROCERIES, "4000.00")]),
                spent(Currency::USD, &[(GROCERIES, "1.00")]),
            ];
        });
        let made = create(&fakes, hundred(user, Some(GROCERIES), Period::Month)).await;
        fakes.clock.advance(Duration::HOUR);
        let change = BudgetChange {
            limit: limit("4.00"),
            currency: Currency::USD,
        };
        let input = UpdateBudgetInput {
            user,
            id: made.budget.id,
            change,
        };

        let changed = fakes.update_budget().execute(input).await.unwrap();

        assert_eq!(changed.progress.unwrap().percent, figure("25.00"));
        let mut expected = made.budget;
        expected.limit = change.limit;
        expected.currency = change.currency;
        expected.updated_at = fakes.clock.now();
        assert_eq!(changed.budget, expected);
    }

    #[tokio::test]
    async fn another_person_s_budget_is_as_one_that_does_not_exist_and_stays() {
        let fakes = Fakes::default();
        let (ana, bea) = (UserId::generate(), UserId::generate());
        let made = create(&fakes, hundred(ana, None, Period::Week)).await;
        let change = BudgetChange {
            limit: limit("1.00"),
            currency: Currency::COP,
        };
        for id in [made.budget.id, BudgetId::generate()] {
            let input = UpdateBudgetInput {
                user: bea,
                id,
                change,
            };
            let refused = fakes.update_budget().execute(input).await;
            assert_code(refused, BudgetsError::BUDGET_NOT_FOUND);
        }
        let listed = fakes.list_budgets().execute(ana).await.unwrap();
        assert_eq!(listed.budgets, vec![made]);
    }

    #[tokio::test]
    async fn an_outage_of_either_port_changes_nothing() {
        let downs: [fn(&Fakes, bool); 2] = [
            |fakes, down| fakes.budgets.outage.set(down),
            |fakes, down| fakes.spending.outage.set(down),
        ];
        for down in downs {
            let fakes = Fakes::default();
            let user = UserId::generate();
            let made = create(&fakes, hundred(user, None, Period::Month)).await;
            let input = UpdateBudgetInput {
                user,
                id: made.budget.id,
                change: BudgetChange {
                    limit: limit("1.00"),
                    currency: Currency::COP,
                },
            };
            down(&fakes, true);
            let refused = fakes.update_budget().execute(input).await;
            assert_code(refused, BudgetsError::UNAVAILABLE);
            down(&fakes, false);
            let listed = fakes.list_budgets().execute(user).await.unwrap();
            assert_eq!(listed.budgets, vec![made]);
        }
    }
}
