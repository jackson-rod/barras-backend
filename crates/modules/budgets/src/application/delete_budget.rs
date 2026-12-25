//! `DeleteBudget`: a budget gone for good, whatever its category (BAR-43 spec §3.4, §3.6).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::budget::BudgetId;
use crate::domain::errors::BudgetsError;
use crate::ports::BudgetStore;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeleteBudgetInput {
    pub user: UserId,
    pub id: BudgetId,
}

/// Deletes one of the person's budgets.
pub struct DeleteBudget {
    pub budgets: Arc<dyn BudgetStore>,
}

impl DeleteBudget {
    pub async fn execute(&self, input: DeleteBudgetInput) -> Result<(), BudgetsError> {
        self.budgets.delete(input.user, input.id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::{assert_code, create, hundred};
    use crate::domain::period::Period;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_deleted_budget_is_gone_and_frees_its_category() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let input = hundred(user, None, Period::Month);
        let gone = DeleteBudgetInput {
            user,
            id: create(&fakes, input).await.budget.id,
        };
        fakes.delete_budget().execute(gone).await.unwrap();
        let again = fakes.delete_budget().execute(gone).await;
        assert_code(again, BudgetsError::BUDGET_NOT_FOUND);
        create(&fakes, input).await;
    }

    #[tokio::test]
    async fn another_person_s_budget_stays() {
        let fakes = Fakes::default();
        let (ana, bea) = (UserId::generate(), UserId::generate());
        let made = create(&fakes, hundred(ana, None, Period::Month)).await;
        let theirs = DeleteBudgetInput {
            user: bea,
            id: made.budget.id,
        };
        let refused = fakes.delete_budget().execute(theirs).await;
        assert_code(refused, BudgetsError::BUDGET_NOT_FOUND);
        let listed = fakes.list_budgets().execute(ana).await.unwrap();
        assert_eq!(listed.budgets, vec![made]);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.budgets.outage.set(true);
        let input = DeleteBudgetInput {
            user: UserId::generate(),
            id: BudgetId::generate(),
        };
        let refused = fakes.delete_budget().execute(input).await;
        assert_code(refused, BudgetsError::UNAVAILABLE);
    }
}
