//! `OnboardingStore`, where a person's onboarding lives (BAR-19 plan S7).

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use crate::domain::errors::SettingsError;
use crate::domain::onboarding::Onboarding;
use crate::domain::progress::Progress;
use crate::domain::step::StepAnswer;

/// A person's progress through onboarding and their answers. It shares its row with
/// `SettingsStore`: step 2's display currency is the setting, and the progress is the one the
/// settings answer. A write happens at `now`, the time the use case read from the kernel's
/// `Clock`, as `SettingsStore`'s do. Every failure of the store is `Unavailable`.
#[async_trait]
pub trait OnboardingStore: Send + Sync {
    /// The person's onboarding, `Onboarding::new_person()` when they have saved nothing.
    async fn read(&self, user: UserId) -> Result<Onboarding, SettingsError>;

    /// In one step, under a lock on the progress: moves it with `progress::advance`, which
    /// refuses every step before the name and then writes nothing, replaces the step's answer,
    /// and for step 2 the display currency, `None` included. Answers the progress.
    async fn save_step(
        &self,
        user: UserId,
        answer: StepAnswer,
        now: OffsetDateTime,
    ) -> Result<Progress, SettingsError>;

    /// Records that the person's name is saved: the progress moves to step 1 unless it is past
    /// it already. Answers the progress.
    async fn mark_named(
        &self,
        user: UserId,
        now: OffsetDateTime,
    ) -> Result<Progress, SettingsError>;

    /// In one step, under a lock on the progress: finishes onboarding at `now` with
    /// `progress::complete`, which keeps the time of a first finish. Answers the progress.
    async fn complete(&self, user: UserId, now: OffsetDateTime) -> Result<Progress, SettingsError>;
}
