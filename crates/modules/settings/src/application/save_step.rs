//! `SaveStep`: the answer to a step from 2 to 7, each answered or skipped (BAR-96 spec §3.5;
//! BAR-19 plan R4).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::SettingsError;
use crate::domain::progress::Progress;
use crate::domain::step::StepAnswer;
use crate::ports::OnboardingStore;

/// The step's answer, which replaces the one saved before: an answer of `None`s clears it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveStepInput {
    pub user: UserId,
    pub answer: StepAnswer,
}

/// Saves a step's answer and moves the progress, in one step of the store, which refuses every
/// step before the name. After the finish a save changes the answer alone.
pub struct SaveStep {
    pub onboarding: Arc<dyn OnboardingStore>,
    pub clock: Arc<dyn Clock>,
}

impl SaveStep {
    pub async fn execute(&self, input: SaveStepInput) -> Result<Progress, SettingsError> {
        self.onboarding
            .save_step(input.user, input.answer, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, Currency};
    use rust_decimal::Decimal;
    use time::Duration;

    use super::*;

    use crate::application::tests::{assert_unavailable, named};
    use crate::domain::budget_plan::BudgetPlan;
    use crate::domain::crypto::Crypto;
    use crate::domain::expense_kind::ExpenseKind;
    use crate::domain::fixed_expenses::FixedExpenses;
    use crate::domain::goal::Goal;
    use crate::domain::income::Income;
    use crate::domain::institution::Institution;
    use crate::domain::onboarding::Onboarding;
    use crate::domain::picks::{Goals, Picks};
    use crate::domain::plan_choice::PlanChoice;
    use crate::domain::step::Preferences;
    use crate::domain::stock_interest::StockInterest;
    use crate::testing::{Fakes, Times};

    fn preferences(currency: Option<Currency>) -> Preferences {
        Preferences {
            display_currency: currency,
            cryptos: Some(Picks::new(vec![Crypto::Btc, Crypto::Sol]).unwrap()),
            stock_interest: Some(StockInterest::AlreadyInvest),
        }
    }

    /// An answer to each step from 2 to 7.
    fn answers() -> Vec<StepAnswer> {
        vec![
            StepAnswer::Preferences(preferences(Some(Currency::COP))),
            StepAnswer::Institutions(Some(
                Picks::new(vec![Institution::Nu, Institution::Binance]).unwrap(),
            )),
            StepAnswer::Income(Some(
                Income::new(Currency::COP, Decimal::new(4_500_000, 0), None).unwrap(),
            )),
            StepAnswer::FixedExpenses(Some(
                FixedExpenses::new(
                    Picks::new(vec![ExpenseKind::Housing, ExpenseKind::Debt]).unwrap(),
                    Currency::COP,
                    Decimal::new(1_800_000, 0),
                )
                .unwrap(),
            )),
            StepAnswer::BudgetPlan(Some(
                PlanChoice::new(BudgetPlan::Balanced, None, None, None).unwrap(),
            )),
            StepAnswer::Goals(Some(Goals::new(vec![Goal::GrowMoney]).unwrap())),
        ]
    }

    /// Each answer of `answers()` given again: the same step, another answer.
    fn other_answers() -> Vec<StepAnswer> {
        vec![
            StepAnswer::Preferences(Preferences {
                stock_interest: Some(StockInterest::NotNow),
                ..preferences(Some(Currency::EUR))
            }),
            StepAnswer::Institutions(Some(Picks::new(vec![Institution::Nequi]).unwrap())),
            StepAnswer::Income(Some(
                Income::new(
                    Currency::USD,
                    Decimal::new(2_000, 0),
                    Some(Decimal::new(2_400, 0)),
                )
                .unwrap(),
            )),
            StepAnswer::FixedExpenses(Some(
                FixedExpenses::new(
                    Picks::new(vec![ExpenseKind::Health]).unwrap(),
                    Currency::USD,
                    Decimal::new(300, 0),
                )
                .unwrap(),
            )),
            StepAnswer::BudgetPlan(Some(
                PlanChoice::new(BudgetPlan::Custom, Some(40), Some(30), Some(30)).unwrap(),
            )),
            StepAnswer::Goals(Some(
                Goals::new(vec![Goal::GetOutOfDebt, Goal::SaveForGoal]).unwrap(),
            )),
        ]
    }

    /// Each step skipped: the answer `{}`.
    fn skipped() -> Vec<StepAnswer> {
        vec![
            StepAnswer::Preferences(Preferences {
                display_currency: None,
                cryptos: None,
                stock_interest: None,
            }),
            StepAnswer::Institutions(None),
            StepAnswer::Income(None),
            StepAnswer::FixedExpenses(None),
            StepAnswer::BudgetPlan(None),
            StepAnswer::Goals(None),
        ]
    }

    /// The answer of its step that the onboarding holds.
    fn held(onboarding: &Onboarding, answer: &StepAnswer) -> StepAnswer {
        match answer {
            StepAnswer::Preferences(_) => StepAnswer::Preferences(onboarding.preferences.clone()),
            StepAnswer::Institutions(_) => {
                StepAnswer::Institutions(onboarding.institutions.clone())
            }
            StepAnswer::Income(_) => StepAnswer::Income(onboarding.income),
            StepAnswer::FixedExpenses(_) => {
                StepAnswer::FixedExpenses(onboarding.fixed_expenses.clone())
            }
            StepAnswer::BudgetPlan(_) => StepAnswer::BudgetPlan(onboarding.budget_plan),
            StepAnswer::Goals(_) => StepAnswer::Goals(onboarding.goals.clone()),
        }
    }

    async fn save(
        fakes: &Fakes,
        user: UserId,
        answer: StepAnswer,
    ) -> Result<Progress, SettingsError> {
        fakes
            .save_step()
            .execute(SaveStepInput { user, answer })
            .await
    }

    #[tokio::test]
    async fn a_save_replaces_the_steps_answer() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;

        for (first, second) in answers().into_iter().zip(other_answers()) {
            save(&fakes, user, first).await.unwrap();
            save(&fakes, user, second.clone()).await.unwrap();

            let onboarding = fakes.get_onboarding().execute(user).await.unwrap();
            assert_eq!(held(&onboarding, &second), second);
        }
    }

    #[tokio::test]
    async fn an_empty_answer_clears_the_step() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;

        for (answer, empty) in answers().into_iter().zip(skipped()) {
            save(&fakes, user, answer).await.unwrap();
            save(&fakes, user, empty.clone()).await.unwrap();

            let onboarding = fakes.get_onboarding().execute(user).await.unwrap();
            assert_eq!(held(&onboarding, &empty), empty);
        }
    }

    #[tokio::test]
    async fn each_step_moves_the_progress_to_it_and_never_back() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;

        for (answer, step) in answers().into_iter().zip(2..) {
            let progress = save(&fakes, user, answer).await.unwrap();
            assert_eq!(progress, Progress::new(step, None).unwrap());
        }
        let progress = save(&fakes, user, StepAnswer::Institutions(None))
            .await
            .unwrap();
        assert_eq!(progress.last_step(), 7);
    }

    #[tokio::test]
    async fn before_the_name_every_step_is_refused_and_nothing_is_written() {
        let fakes = Fakes::default();
        let user = UserId::generate();

        for answer in answers() {
            let error = save(&fakes, user, answer).await.unwrap_err();
            assert_eq!(error.code(), SettingsError::NAME_REQUIRED);
        }
        assert!(!fakes.store.holds(user));
    }

    #[tokio::test]
    async fn step_2_with_the_display_currency_keeps_it_and_without_it_clears_it() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;

        save(
            &fakes,
            user,
            StepAnswer::Preferences(preferences(Some(Currency::VES))),
        )
        .await
        .unwrap();
        let settings = fakes.get_settings().execute(user).await.unwrap();
        assert_eq!(settings.display_currency, Some(Currency::VES));

        save(&fakes, user, StepAnswer::Preferences(preferences(None)))
            .await
            .unwrap();
        let settings = fakes.get_settings().execute(user).await.unwrap();
        assert_eq!(settings.display_currency, None);
        assert_eq!(settings.display_currency_in_force(), Currency::USD);
    }

    #[tokio::test]
    async fn a_save_after_the_finish_changes_the_answer_alone() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;
        fakes.complete_onboarding().execute(user).await.unwrap();

        let progress = save(&fakes, user, StepAnswer::Income(None)).await.unwrap();

        assert_eq!(progress.last_step(), 4);
        assert_eq!(progress.completed_at(), Some(fakes.clock.now()));
    }

    #[tokio::test]
    async fn writes_at_the_clocks_time() {
        let fakes = Fakes::default();
        fakes.clock.advance(Duration::minutes(1));
        let user = named(&fakes).await;
        let made = fakes.clock.now();
        fakes.clock.advance(Duration::minutes(2));

        save(&fakes, user, StepAnswer::Goals(None)).await.unwrap();

        let times = Times {
            created_at: made,
            updated_at: fakes.clock.now(),
        };
        assert_eq!(fakes.store.times(user), Some(times));
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;
        fakes.store.outage.set(true);

        assert_unavailable(save(&fakes, user, StepAnswer::Goals(None)).await);
    }
}
