//! `Settings`: a person's settings, which each settings write answers.

use barras_kernel::fixed_code::FixedCode;
use barras_settings::domain::settings;
use serde::Serialize;
use utoipa::ToSchema;

use super::{OnboardingProgress, codes, currency_code};

/// A person's settings as they apply now, and how far their onboarding went, so that the app
/// knows on start whether to show it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Settings {
    /// The currency the app shows amounts in: the person's, or USD when they chose none.
    #[schema(pattern = "^[A-Z]{3}$")]
    display_currency: String,
    /// A code of `languages` in `GET /api/v1/options`; `null` follows the phone's language.
    language: Option<String>,
    /// A code of `homePeriods` in `GET /api/v1/options`: the person's, or `one_day` when they
    /// chose none.
    home_period: &'static str,
    /// The time zone the person's months are counted in, by its IANA name: the last the app sent,
    /// or `America/Bogota` when it sent none.
    time_zone: String,
    /// The codes of `tours` in `GET /api/v1/options` the person has seen.
    tours_seen: Vec<String>,
    /// The four kinds of push notification, in this order, each on or off: the person's choice,
    /// or the kind's default when they moved none.
    notifications: Vec<NotificationSetting>,
    onboarding: OnboardingProgress,
}

/// One switch of the notifications as it applies now.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NotificationSetting {
    /// The kind of notification: `price_alerts`, `trends`, `news` or `goals`.
    kind: &'static str,
    /// Whether the person gets notifications of the kind.
    enabled: bool,
}

impl From<settings::Settings> for Settings {
    fn from(settings: settings::Settings) -> Self {
        Self {
            display_currency: currency_code(settings.display_currency_in_force()),
            language: settings.language.map(|language| language.code().to_owned()),
            home_period: settings.home_period_in_force().code(),
            time_zone: settings.time_zone_in_force().as_str().to_owned(),
            tours_seen: codes(&settings.tours_seen),
            notifications: settings
                .notifications
                .iter()
                .map(|(kind, enabled)| NotificationSetting {
                    kind: kind.code(),
                    enabled,
                })
                .collect(),
            onboarding: settings.progress.into(),
        }
    }
}
