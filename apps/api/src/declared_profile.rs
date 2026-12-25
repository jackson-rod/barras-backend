//! Budgets' `DeclaredProfile`, bridged to the onboarding settings keeps (BAR-43 spec §3.7; BAR-45
//! plan R8): a module depends on no other, so the composition root hands the call of the port to
//! settings' use case.

use async_trait::async_trait;
use barras_budgets::domain::errors::BudgetsError;
use barras_budgets::domain::start::{Declared, DeclaredIncome};
use barras_budgets::ports::DeclaredProfile;
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{ExpenseCategory, Figure, UserId};
use barras_settings::application::GetOnboarding;
use barras_settings::domain::fixed_expenses::FixedExpenses;
use barras_settings::domain::income::Income;

/// The answers of a person's onboarding.
pub(crate) struct ProfileInOnboarding(pub(crate) GetOnboarding);

#[async_trait]
impl DeclaredProfile for ProfileInOnboarding {
    async fn of(&self, user: UserId) -> Result<Declared, BudgetsError> {
        let onboarding = self.0.execute(user).await;
        let onboarding = onboarding.map_err(|cause| BudgetsError::Unavailable(Box::new(cause)))?;
        let plan = onboarding.budget_plan;
        let fixed_expenses = onboarding.fixed_expenses.as_ref();
        Ok(Declared {
            income: onboarding.income.map(income).transpose()?,
            spending_percent: plan.map(|plan| plan.split().spending),
            fixed_expenses: fixed_expenses.map(categories).transpose()?,
        })
    }
}

fn income(income: Income) -> Result<DeclaredIncome, BudgetsError> {
    let net = Figure::of_sum(income.net());
    Ok(DeclaredIncome {
        net: net.map_err(|cause| BudgetsError::Unavailable(Box::new(cause)))?,
        currency: income.currency(),
    })
}

/// Every kind of fixed expense is a category of expenses by its code, which a test of capital's
/// wiring holds; one that were not is a failure, never a category left out.
fn categories(expenses: &FixedExpenses) -> Result<Vec<ExpenseCategory>, BudgetsError> {
    let kinds = expenses.kinds().as_slice().iter();
    kinds
        .map(|kind| fixed_code::read(kind.code()))
        .collect::<Result<_, _>>()
        .map_err(|cause| BudgetsError::Unavailable(Box::new(cause)))
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_kernel::{AppError as _, Currency, Money, PersonName};
    use barras_settings::application::{SaveNameInput, SaveStepInput};
    use barras_settings::domain::budget_plan::BudgetPlan;
    use barras_settings::domain::expense_kind::ExpenseKind;
    use barras_settings::domain::picks::Picks;
    use barras_settings::domain::plan_choice::PlanChoice;
    use barras_settings::domain::step::StepAnswer;
    use barras_settings::testing::Fakes;

    use super::*;

    #[tokio::test]
    async fn the_answers_are_the_person_s_own_and_none_until_they_give_them() {
        let fakes = Fakes::default();
        let profile = ProfileInOnboarding(fakes.get_onboarding());
        let user = UserId::generate();
        let nothing = Declared {
            income: None,
            spending_percent: None,
            fixed_expenses: None,
        };
        assert_eq!(profile.of(user).await.unwrap(), nothing);

        // The first step, without which no other is kept.
        let named = SaveNameInput {
            user,
            name: PersonName::parse("Ana").unwrap(),
            phone: None,
        };
        fakes.save_name().execute(named).await.unwrap();
        let net = Money::parse_amount("1234.50").unwrap();
        let kinds = Picks::new(vec![ExpenseKind::Housing, ExpenseKind::InternetAndPhone]).unwrap();
        let plan = PlanChoice::new(BudgetPlan::Custom, Some(45), Some(30), Some(25)).unwrap();
        for answer in [
            StepAnswer::Income(Some(Income::new(Currency::USD, net, None).unwrap())),
            StepAnswer::FixedExpenses(Some(FixedExpenses::new(kinds, Currency::COP, net).unwrap())),
            StepAnswer::BudgetPlan(Some(plan)),
        ] {
            let input = SaveStepInput { user, answer };
            fakes.save_step().execute(input).await.unwrap();
        }

        let expected = Declared {
            income: Some(DeclaredIncome {
                net: Figure::of_sum(net).unwrap(),
                currency: Currency::USD,
            }),
            spending_percent: Some(45),
            fixed_expenses: Some(vec![
                ExpenseCategory::Housing,
                ExpenseCategory::InternetAndPhone,
            ]),
        };
        assert_eq!(profile.of(user).await.unwrap(), expected);
        assert_eq!(profile.of(UserId::generate()).await.unwrap(), nothing);
    }

    #[tokio::test]
    async fn settings_that_do_not_answer_are_budgets_unavailable_and_keep_why() {
        let fakes = Fakes::default();
        fakes.store.outage.set(true);
        let profile = ProfileInOnboarding(fakes.get_onboarding());

        let error = profile.of(UserId::generate()).await.unwrap_err();

        assert_eq!(error.code(), BudgetsError::UNAVAILABLE);
        assert!(error.source().is_some());
    }
}
