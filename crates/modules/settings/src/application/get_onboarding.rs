//! `GetOnboarding`: a person's progress and their answers to steps 2 to 7 (BAR-96 spec §3.4).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::SettingsError;
use crate::domain::onboarding::Onboarding;
use crate::ports::OnboardingStore;

/// Reads the onboarding of the signed-in person, in one query.
pub struct GetOnboarding {
    pub onboarding: Arc<dyn OnboardingStore>,
}

impl GetOnboarding {
    pub async fn execute(&self, user: UserId) -> Result<Onboarding, SettingsError> {
        self.onboarding.read(user).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Currency;

    use super::*;

    use crate::application::tests::{assert_unavailable, named};
    use crate::application::{SaveStepInput, SetDisplayCurrencyInput};
    use crate::domain::progress::Progress;
    use crate::domain::step::{Preferences, StepAnswer};
    use crate::domain::stock_interest::StockInterest;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_new_person_has_no_answer_and_has_not_started() {
        let fakes = Fakes::default();

        let onboarding = fakes
            .get_onboarding()
            .execute(UserId::generate())
            .await
            .unwrap();

        assert_eq!(onboarding, Onboarding::new_person());
    }

    #[tokio::test]
    async fn answers_the_progress_and_the_answers_saved() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;
        let preferences = Preferences {
            display_currency: Some(Currency::COP),
            cryptos: None,
            stock_interest: Some(StockInterest::Interested),
        };
        let input = SaveStepInput {
            user,
            answer: StepAnswer::Preferences(preferences.clone()),
        };
        fakes.save_step().execute(input).await.unwrap();

        let onboarding = fakes.get_onboarding().execute(user).await.unwrap();

        assert_eq!(onboarding.progress, Progress::new(2, None).unwrap());
        assert_eq!(onboarding.preferences, preferences);
        assert_eq!(onboarding.institutions, None);
    }

    #[tokio::test]
    async fn step_2_answers_the_display_currency_as_stored() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;
        let input = SetDisplayCurrencyInput {
            user,
            currency: Some(Currency::EUR),
        };
        fakes.set_display_currency().execute(input).await.unwrap();

        let onboarding = fakes.get_onboarding().execute(user).await.unwrap();
        assert_eq!(onboarding.preferences.display_currency, Some(Currency::EUR));

        let input = SetDisplayCurrencyInput {
            user,
            currency: None,
        };
        fakes.set_display_currency().execute(input).await.unwrap();

        let onboarding = fakes.get_onboarding().execute(user).await.unwrap();
        assert_eq!(onboarding.preferences.display_currency, None);
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        fakes.store.outage.set(true);

        assert_unavailable(fakes.get_onboarding().execute(UserId::generate()).await);
    }
}
