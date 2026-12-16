//! `SaveName`: onboarding's first step, the name and the phone number (BAR-96 spec §3.4, §3.5).

use std::sync::Arc;

use barras_kernel::{Clock, PersonName, PhoneNumber, UserId};

use crate::domain::errors::SettingsError;
use crate::domain::progress::Progress;
use crate::ports::{AccountDetails, OnboardingStore};

/// What the first step saves: the name, and the phone number or none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveNameInput {
    pub user: UserId,
    pub name: PersonName,
    pub phone: Option<PhoneNumber>,
}

/// Keeps the name and the phone number on the account, which identity owns, then moves the
/// progress to step 1: two steps, each whole. A failure of the second leaves the name kept, and
/// saving the step again moves the progress.
pub struct SaveName {
    pub accounts: Arc<dyn AccountDetails>,
    pub onboarding: Arc<dyn OnboardingStore>,
    pub clock: Arc<dyn Clock>,
}

impl SaveName {
    pub async fn execute(&self, input: SaveNameInput) -> Result<Progress, SettingsError> {
        self.accounts
            .set(input.user, input.name, input.phone)
            .await?;
        self.onboarding
            .mark_named(input.user, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::Duration;

    use super::*;

    use crate::application::SaveStepInput;
    use crate::application::tests::assert_unavailable;
    use crate::domain::step::StepAnswer;
    use crate::testing::{Fakes, Times};

    fn input(user: UserId) -> SaveNameInput {
        SaveNameInput {
            user,
            name: PersonName::parse("Ana María").unwrap(),
            phone: Some(PhoneNumber::parse("+573001234567").unwrap()),
        }
    }

    #[tokio::test]
    async fn keeps_the_name_and_the_phone_and_moves_the_progress_to_step_1() {
        let fakes = Fakes::default();
        let user = UserId::generate();

        let progress = fakes.save_name().execute(input(user)).await.unwrap();

        assert_eq!(progress, Progress::new(1, None).unwrap());
        let input = input(user);
        assert_eq!(fakes.accounts.of(user), Some((input.name, input.phone)));
    }

    #[tokio::test]
    async fn a_second_save_replaces_the_details_and_keeps_the_place() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.save_name().execute(input(user)).await.unwrap();
        let goals = SaveStepInput {
            user,
            answer: StepAnswer::Goals(None),
        };
        fakes.save_step().execute(goals).await.unwrap();
        let without_phone = SaveNameInput {
            phone: None,
            ..input(user)
        };

        let progress = fakes.save_name().execute(without_phone).await.unwrap();

        assert_eq!(progress.last_step(), 7);
        assert_eq!(fakes.accounts.of(user), Some((input(user).name, None)));
    }

    #[tokio::test]
    async fn writes_the_progress_at_the_clocks_time() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.clock.advance(Duration::minutes(1));
        let made = fakes.clock.now();
        fakes.save_name().execute(input(user)).await.unwrap();
        fakes.clock.advance(Duration::minutes(2));

        fakes.save_name().execute(input(user)).await.unwrap();

        let times = Times {
            created_at: made,
            updated_at: fakes.clock.now(),
        };
        assert_eq!(fakes.store.times(user), Some(times));
    }

    #[tokio::test]
    async fn the_account_failing_is_unavailable_and_leaves_the_progress_where_it_was() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.accounts.outage.set(true);

        assert_unavailable(fakes.save_name().execute(input(user)).await);

        assert_eq!(fakes.accounts.of(user), None);
        assert!(!fakes.store.holds(user));
    }

    #[tokio::test]
    async fn the_progress_failing_keeps_the_name_and_a_second_save_moves_it() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.store.outage.set(true);

        assert_unavailable(fakes.save_name().execute(input(user)).await);
        assert!(fakes.accounts.of(user).is_some());

        fakes.store.outage.set(false);
        let refused = SaveStepInput {
            user,
            answer: StepAnswer::Income(None),
        };
        let error = fakes.save_step().execute(refused).await.unwrap_err();
        assert_eq!(error.code(), SettingsError::NAME_REQUIRED);

        let progress = fakes.save_name().execute(input(user)).await.unwrap();
        assert_eq!(progress.last_step(), 1);
    }
}
