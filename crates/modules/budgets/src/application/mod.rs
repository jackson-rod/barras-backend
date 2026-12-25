//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod create_budget;
mod delete_budget;
mod get_start;
mod list_budgets;
mod update_budget;

pub use create_budget::{CreateBudget, CreateBudgetInput};
pub use delete_budget::{DeleteBudget, DeleteBudgetInput};
pub use get_start::GetStart;
pub use list_budgets::{Days, ListBudgets, ListBudgetsOutput};
pub use update_budget::{UpdateBudget, UpdateBudgetInput};

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Debug;

    use barras_kernel::{AppError, Currency, UserId};

    use crate::application::CreateBudgetInput;
    use crate::domain::budget::BudgetCategory;
    use crate::domain::errors::BudgetsError;
    use crate::domain::limit::tests::limit;
    use crate::domain::period::Period;
    use crate::domain::progress::MeasuredBudget;
    use crate::testing::Fakes;

    /// A budget of 100 pesos.
    pub(crate) fn hundred(
        user: UserId,
        category: Option<BudgetCategory>,
        period: Period,
    ) -> CreateBudgetInput {
        CreateBudgetInput {
            user,
            category,
            period,
            limit: limit("100.00"),
            currency: Currency::COP,
        }
    }

    pub(crate) async fn create(fakes: &Fakes, input: CreateBudgetInput) -> MeasuredBudget {
        fakes.create_budget().execute(input).await.unwrap()
    }

    #[track_caller]
    pub(crate) fn assert_code<T: Debug>(result: Result<T, BudgetsError>, code: &str) {
        assert_eq!(result.unwrap_err().code(), code);
    }
}
