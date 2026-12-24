//! `SettingsStore`, where a person's settings live (BAR-19 plan S7).

use async_trait::async_trait;
use barras_kernel::{Currency, TimeZone, UserId};
use time::OffsetDateTime;

use crate::domain::errors::SettingsError;
use crate::domain::home_period::HomePeriod;
use crate::domain::language::Language;
use crate::domain::notification_kind::NotificationKind;
use crate::domain::settings::Settings;
use crate::domain::tour::Tour;

/// A person's settings, in the row `OnboardingStore` shares. A write happens at `now`, the time the
/// use case read from the kernel's `Clock`: a person's first write makes their row at it, and every
/// write that changes the row records it as the row's last change. Every failure of the store is
/// `Unavailable`; a time zone it does not know is the one refusal, `TimeZoneUnknown`.
#[async_trait]
pub trait SettingsStore: Send + Sync {
    /// The person's settings, `Settings::new_person()` when they have saved none.
    async fn read(&self, user: UserId) -> Result<Settings, SettingsError>;

    /// Sets the display currency, or clears it with `None`, and answers the settings.
    async fn set_display_currency(
        &self,
        user: UserId,
        currency: Option<Currency>,
        now: OffsetDateTime,
    ) -> Result<Settings, SettingsError>;

    /// Sets the language, or clears it with `None`, and answers the settings.
    async fn set_language(
        &self,
        user: UserId,
        language: Option<Language>,
        now: OffsetDateTime,
    ) -> Result<Settings, SettingsError>;

    /// Sets Home's period, or clears it with `None`, and answers the settings.
    async fn set_home_period(
        &self,
        user: UserId,
        period: Option<HomePeriod>,
        now: OffsetDateTime,
    ) -> Result<Settings, SettingsError>;

    /// Sets the time zone, or clears it with `None`, and answers the settings. The step that saves
    /// asks whether the name exists: one that does not is `TimeZoneUnknown`, and nothing changes.
    async fn set_time_zone(
        &self,
        user: UserId,
        time_zone: Option<TimeZone>,
        now: OffsetDateTime,
    ) -> Result<Settings, SettingsError>;

    /// Adds the tour to those seen, after the others, unless they hold it already, which changes
    /// nothing.
    async fn mark_tour_seen(
        &self,
        user: UserId,
        tour: Tour,
        now: OffsetDateTime,
    ) -> Result<(), SettingsError>;

    /// Stores the person's choice for `kind`, then answers their settings: two statements, since a
    /// read in the upsert's statement would not see the row it writes.
    async fn set_notification(
        &self,
        user: UserId,
        kind: NotificationKind,
        enabled: bool,
    ) -> Result<Settings, SettingsError>;
}
