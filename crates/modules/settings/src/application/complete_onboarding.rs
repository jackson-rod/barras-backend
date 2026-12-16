//! `CompleteOnboarding`: the person finishes onboarding (BAR-96 spec §3.5).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::SettingsError;
use crate::domain::progress::Progress;
use crate::ports::OnboardingStore;

/// Finishes onboarding now, at any step after the name, in one step of the store. A second
/// finish answers the time of the first.
pub struct CompleteOnboarding {
    pub onboarding: Arc<dyn OnboardingStore>,
    pub clock: Arc<dyn Clock>,
}

impl CompleteOnboarding {
    pub async fn execute(&self, user: UserId) -> Result<Progress, SettingsError> {
        self.onboarding.complete(user, self.clock.now()).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::Duration;

    use super::*;

    use crate::application::tests::{assert_unavailable, named};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn finishes_at_the_clocks_time_and_keeps_the_place() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;
        fakes.clock.advance(Duration::minutes(3));

        let progress = fakes.complete_onboarding().execute(user).await.unwrap();

        assert_eq!(progress, Progress::new(1, Some(fakes.clock.now())).unwrap());
    }

    #[tokio::test]
    async fn two_calls_answer_the_same_time() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;
        let first = fakes.complete_onboarding().execute(user).await.unwrap();
        fakes.clock.advance(Duration::days(1));

        let second = fakes.complete_onboarding().execute(user).await.unwrap();

        assert_eq!(second, first);
    }

    #[tokio::test]
    async fn before_the_name_it_is_refused() {
        let fakes = Fakes::default();
        let user = UserId::generate();

        let error = fakes.complete_onboarding().execute(user).await.unwrap_err();

        assert_eq!(error.code(), SettingsError::NAME_REQUIRED);
        assert!(!fakes.store.holds(user));
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;
        fakes.store.outage.set(true);

        assert_unavailable(fakes.complete_onboarding().execute(user).await);
    }
}
