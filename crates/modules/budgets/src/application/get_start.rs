//! `GetStart`: where a person's first budgets start (BAR-43 spec §3.7).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::BudgetsError;
use crate::domain::start::BudgetStart;
use crate::ports::DeclaredProfile;

/// Works the start out of what the person said at the onboarding. It creates no budget.
pub struct GetStart {
    pub profile: Arc<dyn DeclaredProfile>,
}

impl GetStart {
    pub async fn execute(&self, user: UserId) -> Result<BudgetStart, BudgetsError> {
        Ok(BudgetStart::of(self.profile.of(user).await?))
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{Currency, ExpenseCategory};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::limit::tests::limit;
    use crate::domain::spending::tests::figure;
    use crate::domain::start::{Declared, DeclaredIncome, MonthlyLimit};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn the_start_is_the_person_s_own_and_makes_no_budget() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let categories = Some(vec![ExpenseCategory::Housing]);
        let declared = Declared {
            income: Some(DeclaredIncome {
                net: figure("2000.00"),
                currency: Currency::COP,
            }),
            spending_percent: Some(55),
            fixed_expenses: categories.clone(),
        };
        fakes.profile.set(user, declared);

        let start = fakes.get_start().execute(user).await.unwrap();

        let monthly_limit = Some(MonthlyLimit {
            limit: limit("1100.00"),
            currency: Currency::COP,
        });
        let expected = BudgetStart {
            monthly_limit,
            categories,
        };
        assert_eq!(start, expected);
        let listed = fakes.list_budgets().execute(user).await.unwrap();
        assert_eq!(listed.budgets, vec![]);
        let other = fakes.get_start().execute(UserId::generate()).await.unwrap();
        assert_eq!((other.monthly_limit, other.categories), (None, None));
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_profile_is_down() {
        let fakes = Fakes::default();
        fakes.profile.outage.set(true);
        let refused = fakes.get_start().execute(UserId::generate()).await;
        assert_code(refused, BudgetsError::UNAVAILABLE);
    }
}
