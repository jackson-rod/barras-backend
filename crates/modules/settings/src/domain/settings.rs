//! `Settings`: a person's display currency, language, Home's period, time zone, tours seen,
//! onboarding progress and switches of the notifications (BAR-96 spec §3.7; BAR-19 plan S6; BAR-97
//! spec §3.13, §3.14; BAR-43 spec §3.5).

use barras_kernel::{Currency, TimeZone};

use super::currencies::DEFAULT_DISPLAY_CURRENCY;
use super::home_period::HomePeriod;
use super::language::Language;
use super::notifications::Notifications;
use super::progress::Progress;
use super::tour::Tour;

/// A person's settings, `None` where they have set nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub display_currency: Option<Currency>,
    pub language: Option<Language>,
    pub home_period: Option<HomePeriod>,
    pub time_zone: Option<TimeZone>,
    /// In the order the tours were marked seen.
    pub tours_seen: Vec<Tour>,
    pub progress: Progress,
    pub notifications: Notifications,
}

impl Settings {
    /// The settings of a person who has saved none, which a read with no row answers.
    pub fn new_person() -> Self {
        Self {
            display_currency: None,
            language: None,
            home_period: None,
            time_zone: None,
            tours_seen: Vec::new(),
            progress: Progress::not_started(),
            notifications: Notifications::default(),
        }
    }

    /// The currency the app shows money in: the person's, or USD until they pick one.
    pub fn display_currency_in_force(&self) -> Currency {
        self.display_currency.unwrap_or(DEFAULT_DISPLAY_CURRENCY)
    }

    /// The period of Home's change: the person's, or one day until they pick one.
    pub fn home_period_in_force(&self) -> HomePeriod {
        self.home_period.unwrap_or(HomePeriod::OneDay)
    }

    /// The time zone the person's months are counted in: theirs, or `America/Bogota` until the app
    /// sends one.
    pub fn time_zone_in_force(&self) -> TimeZone {
        self.time_zone.clone().unwrap_or(TimeZone::DEFAULT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_person_has_set_nothing() {
        let settings = Settings::new_person();
        assert_eq!(settings.display_currency, None);
        assert_eq!(settings.language, None);
        assert_eq!(settings.home_period, None);
        assert_eq!(settings.time_zone, None);
        assert!(settings.tours_seen.is_empty());
        assert_eq!(settings.progress, Progress::not_started());
        assert_eq!(settings.notifications, Notifications::default());
    }

    #[test]
    fn the_period_in_force_is_one_day_until_one_is_set() {
        let mut settings = Settings::new_person();
        assert_eq!(settings.home_period_in_force(), HomePeriod::OneDay);
        settings.home_period = Some(HomePeriod::ThirtyDays);
        assert_eq!(settings.home_period_in_force(), HomePeriod::ThirtyDays);
    }

    #[test]
    fn the_time_zone_in_force_is_bogota_until_one_is_set() {
        let mut settings = Settings::new_person();
        assert_eq!(settings.time_zone_in_force().as_str(), "America/Bogota");
        let madrid = TimeZone::parse("Europe/Madrid").unwrap();
        settings.time_zone = Some(madrid.clone());
        assert_eq!(settings.time_zone_in_force(), madrid);
    }

    #[test]
    fn the_currency_in_force_is_usd_until_one_is_set() {
        let mut settings = Settings::new_person();
        assert_eq!(settings.display_currency_in_force(), Currency::USD);
        settings.display_currency = Some(Currency::COP);
        assert_eq!(settings.display_currency_in_force(), Currency::COP);
    }
}
