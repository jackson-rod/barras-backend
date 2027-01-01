//! Settings' ports as `barras-api` wires them (BAR-19 plan S8, S9, S13; BAR-31 plan S12):
//! Postgres keeps the onboarding, the settings and the push token of each session, and identity
//! keeps the name and the phone number the onboarding saves, on the person's account, through a
//! bridge to its use case.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_http::SettingsUseCases;
use barras_adapter_postgres::{
    DeviceTokenRepository, OnboardingRepository, Pools, SettingsRepository,
};
use barras_identity::application::{SetAccountDetails, SetAccountDetailsInput};
use barras_identity::domain::session::SessionLifetimes;
use barras_kernel::{
    Clock, Currency, PersonName, PhoneNumber, SessionId, SystemClock, TimeZone, UserId,
};
use barras_settings::application::{
    CompleteOnboarding, ForgetPushToken, GetOnboarding, GetSettings, KeepPushToken, ListOptions,
    MarkTourSeen, SaveName, SaveStep, SetDisplayCurrency, SetHomePeriod, SetLanguage,
    SetNotification, SetTimeZone,
};
use barras_settings::domain::errors::SettingsError;
use barras_settings::domain::home_period::HomePeriod;
use barras_settings::domain::language::Language;
use barras_settings::domain::notification_kind::NotificationKind;
use barras_settings::domain::onboarding::Onboarding;
use barras_settings::domain::progress::Progress;
use barras_settings::domain::push_ticket::PushTicket;
use barras_settings::domain::push_token::PushToken;
use barras_settings::domain::settings::Settings;
use barras_settings::domain::step::StepAnswer;
use barras_settings::domain::tour::Tour;
use barras_settings::ports::{
    AccountDetails, DeviceTokenStore, OnboardingStore, SettingsStore, Targets,
};
use time::OffsetDateTime;

/// Every port settings' use cases take, and the clock they read.
pub struct SettingsPorts {
    onboarding: Arc<dyn OnboardingStore>,
    settings: Arc<dyn SettingsStore>,
    tokens: Arc<dyn DeviceTokenStore>,
    accounts: Arc<dyn AccountDetails>,
    clock: Arc<dyn Clock>,
}

impl SettingsPorts {
    /// The stores on `pools`, the name kept by identity's `set_account_details`, at the time
    /// `clock` gives: identity's own, in the binary. Nothing connects until a port is used.
    pub fn wire(
        pools: &Pools,
        set_account_details: SetAccountDetails,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            onboarding: Arc::new(OnboardingRepository::new(pools)),
            settings: Arc::new(SettingsRepository::new(pools)),
            // A token is a target while its session lives, by identity's rule (BAR-31 plan S4).
            tokens: Arc::new(DeviceTokenRepository::new(
                pools,
                SessionLifetimes::STANDARD,
            )),
            accounts: Arc::new(AccountDetailsBridge {
                set_account_details,
            }),
            clock,
        }
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document: no store and no account. The options, which live in code, still answer.
    pub fn offline() -> Self {
        let unwired = Arc::new(Unwired);
        Self {
            onboarding: Arc::clone(&unwired) as Arc<dyn OnboardingStore>,
            settings: Arc::clone(&unwired) as Arc<dyn SettingsStore>,
            tokens: Arc::clone(&unwired) as Arc<dyn DeviceTokenStore>,
            accounts: unwired,
            clock: Arc::new(SystemClock),
        }
    }

    /// The use case of a person's onboarding, on which budgets' `DeclaredProfile` is bridged.
    pub(crate) fn get_onboarding(&self) -> GetOnboarding {
        GetOnboarding {
            onboarding: Arc::clone(&self.onboarding),
        }
    }

    /// The use case of a person's settings, on which goals' `Person` is bridged.
    pub(crate) fn get_settings(&self) -> GetSettings {
        GetSettings {
            settings: Arc::clone(&self.settings),
        }
    }

    /// The use cases of the onboarding and settings routes, on these ports.
    pub(crate) fn use_cases(self) -> SettingsUseCases {
        let get_settings = self.get_settings();
        SettingsUseCases {
            get_onboarding: self.get_onboarding(),
            save_name: SaveName {
                accounts: self.accounts,
                onboarding: Arc::clone(&self.onboarding),
                clock: Arc::clone(&self.clock),
            },
            save_step: SaveStep {
                onboarding: Arc::clone(&self.onboarding),
                clock: Arc::clone(&self.clock),
            },
            complete_onboarding: CompleteOnboarding {
                onboarding: self.onboarding,
                clock: Arc::clone(&self.clock),
            },
            get_settings,
            set_display_currency: SetDisplayCurrency {
                settings: Arc::clone(&self.settings),
                clock: Arc::clone(&self.clock),
            },
            set_language: SetLanguage {
                settings: Arc::clone(&self.settings),
                clock: Arc::clone(&self.clock),
            },
            set_home_period: SetHomePeriod {
                settings: Arc::clone(&self.settings),
                clock: Arc::clone(&self.clock),
            },
            set_time_zone: SetTimeZone {
                settings: Arc::clone(&self.settings),
                clock: Arc::clone(&self.clock),
            },
            set_notification: SetNotification {
                settings: Arc::clone(&self.settings),
            },
            mark_tour_seen: MarkTourSeen {
                settings: self.settings,
                clock: Arc::clone(&self.clock),
            },
            keep_push_token: KeepPushToken {
                tokens: Arc::clone(&self.tokens),
                clock: self.clock,
            },
            forget_push_token: ForgetPushToken {
                tokens: self.tokens,
            },
            list_options: ListOptions,
        }
    }
}

/// Settings' `AccountDetails`, bridged to identity's use case (ADR-0003). Whatever identity
/// answers but success is settings' outage, with identity's error as its source for the logs: the
/// name was validated at the boundary, so the account's store is all that can fail (BAR-19 plan
/// S8).
struct AccountDetailsBridge {
    set_account_details: SetAccountDetails,
}

#[async_trait]
impl AccountDetails for AccountDetailsBridge {
    async fn set(
        &self,
        user: UserId,
        name: PersonName,
        phone: Option<PhoneNumber>,
    ) -> Result<(), SettingsError> {
        self.set_account_details
            .execute(SetAccountDetailsInput { user, name, phone })
            .await
            .map_err(|error| SettingsError::Unavailable(Box::new(error)))
    }
}

/// The stand-in of every port of the offline app, which answers each call unavailable.
#[derive(Debug)]
struct Unwired;

impl fmt::Display for Unwired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("settings is not wired: this app serves no requests")
    }
}

impl Error for Unwired {}

fn unavailable() -> SettingsError {
    SettingsError::Unavailable(Box::new(Unwired))
}

#[async_trait]
impl OnboardingStore for Unwired {
    async fn read(&self, _user: UserId) -> Result<Onboarding, SettingsError> {
        Err(unavailable())
    }

    async fn save_step(
        &self,
        _user: UserId,
        _answer: StepAnswer,
        _now: OffsetDateTime,
    ) -> Result<Progress, SettingsError> {
        Err(unavailable())
    }

    async fn mark_named(
        &self,
        _user: UserId,
        _now: OffsetDateTime,
    ) -> Result<Progress, SettingsError> {
        Err(unavailable())
    }

    async fn complete(
        &self,
        _user: UserId,
        _now: OffsetDateTime,
    ) -> Result<Progress, SettingsError> {
        Err(unavailable())
    }
}

#[async_trait]
impl SettingsStore for Unwired {
    async fn read(&self, _user: UserId) -> Result<Settings, SettingsError> {
        Err(unavailable())
    }

    async fn set_display_currency(
        &self,
        _user: UserId,
        _currency: Option<Currency>,
        _now: OffsetDateTime,
    ) -> Result<Settings, SettingsError> {
        Err(unavailable())
    }

    async fn set_language(
        &self,
        _user: UserId,
        _language: Option<Language>,
        _now: OffsetDateTime,
    ) -> Result<Settings, SettingsError> {
        Err(unavailable())
    }

    async fn set_home_period(
        &self,
        _user: UserId,
        _period: Option<HomePeriod>,
        _now: OffsetDateTime,
    ) -> Result<Settings, SettingsError> {
        Err(unavailable())
    }

    async fn set_time_zone(
        &self,
        _user: UserId,
        _time_zone: Option<TimeZone>,
        _now: OffsetDateTime,
    ) -> Result<Settings, SettingsError> {
        Err(unavailable())
    }

    async fn mark_tour_seen(
        &self,
        _user: UserId,
        _tour: Tour,
        _now: OffsetDateTime,
    ) -> Result<(), SettingsError> {
        Err(unavailable())
    }

    async fn set_notification(
        &self,
        _user: UserId,
        _kind: NotificationKind,
        _enabled: bool,
    ) -> Result<Settings, SettingsError> {
        Err(unavailable())
    }
}

#[async_trait]
impl AccountDetails for Unwired {
    async fn set(
        &self,
        _user: UserId,
        _name: PersonName,
        _phone: Option<PhoneNumber>,
    ) -> Result<(), SettingsError> {
        Err(unavailable())
    }
}

#[async_trait]
impl DeviceTokenStore for Unwired {
    async fn keep(
        &self,
        _user: UserId,
        _session: SessionId,
        _token: &PushToken,
        _now: OffsetDateTime,
    ) -> Result<(), SettingsError> {
        Err(unavailable())
    }

    async fn forget(&self, _user: UserId, _session: SessionId) -> Result<(), SettingsError> {
        Err(unavailable())
    }

    async fn targets(
        &self,
        _user: UserId,
        _kind: NotificationKind,
        _now: OffsetDateTime,
    ) -> Result<Targets, SettingsError> {
        Err(unavailable())
    }

    async fn forget_tokens(&self, _tokens: &[PushToken]) -> Result<u64, SettingsError> {
        Err(unavailable())
    }

    async fn forget_unchanged(&self, _tickets: &[PushTicket]) -> Result<u64, SettingsError> {
        Err(unavailable())
    }

    async fn prune(&self, _now: OffsetDateTime) -> Result<u64, SettingsError> {
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests;
