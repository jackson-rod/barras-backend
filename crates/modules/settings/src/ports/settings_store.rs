//! `SettingsStore`, where a person's settings live (BAR-19 plan S7).

use async_trait::async_trait;
use barras_kernel::{Currency, UserId};

use crate::domain::errors::SettingsError;
use crate::domain::language::Language;
use crate::domain::settings::Settings;
use crate::domain::tour::Tour;

/// A person's settings, in the row `OnboardingStore` shares. Every failure of the store is
/// `Unavailable`.
#[async_trait]
pub trait SettingsStore: Send + Sync {
    /// The person's settings, `Settings::new_person()` when they have saved none.
    async fn read(&self, user: UserId) -> Result<Settings, SettingsError>;

    /// Sets the display currency, or clears it with `None`, and answers the settings.
    async fn set_display_currency(
        &self,
        user: UserId,
        currency: Option<Currency>,
    ) -> Result<Settings, SettingsError>;

    /// Sets the language, or clears it with `None`, and answers the settings.
    async fn set_language(
        &self,
        user: UserId,
        language: Option<Language>,
    ) -> Result<Settings, SettingsError>;

    /// Adds the tour to those seen, after the others, unless they hold it already.
    async fn mark_tour_seen(&self, user: UserId, tour: Tour) -> Result<(), SettingsError>;
}
