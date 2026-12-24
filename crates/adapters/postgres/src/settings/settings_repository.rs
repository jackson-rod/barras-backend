//! `SettingsStore` on `barras.user_settings` and `barras.notification_preferences`, on the primary
//! pool. Every method but `set_notification` is one statement, which answers the person's switches
//! with their settings: a write of a setting is an upsert, since a person's first write makes their
//! row. `set_notification` is two, the switch's upsert then `read`, since a read in the upsert's
//! statement would not see the row it writes. A write of a setting binds the time it is handed, the
//! kernel's `Clock` read by the use case, never the database's `now()`: the insert sets
//! `created_at` and `updated_at` to it, and the conflict moves `updated_at` alone. A switch keeps no
//! time.

use async_trait::async_trait;
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{Currency, TimeZone, UserId};
use barras_settings::domain::errors::SettingsError;
use barras_settings::domain::home_period::HomePeriod;
use barras_settings::domain::language::Language;
use barras_settings::domain::notification_kind::NotificationKind;
use barras_settings::domain::notifications::Notifications;
use barras_settings::domain::progress::Progress;
use barras_settings::domain::settings::Settings;
use barras_settings::domain::tour::Tour;
use barras_settings::ports::SettingsStore;
use sqlx::PgPool;
use time::OffsetDateTime;

use super::{StoreError, database};
use crate::Pools;

/// The tables the repository holds, as their unreadable rows name them.
const TABLE: &str = "user_settings";
const PREFERENCES: &str = "notification_preferences";

/// Each person's display currency, language, Home's period, time zone, tours seen, place in onboarding and
/// switches of the notifications.
#[derive(Debug, Clone)]
pub struct SettingsRepository {
    pool: PgPool,
}

impl SettingsRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl SettingsStore for SettingsRepository {
    async fn read(&self, user: UserId) -> Result<Settings, SettingsError> {
        // One row for any person: the join leaves the settings null for one who has written none,
        // and the two coalesces give such a person a new person's progress and tours.
        let row = sqlx::query_as!(
            SettingsRow,
            "SELECT s.display_currency, s.language, s.home_period, s.time_zone,
                    COALESCE(s.onboarding_last_step, 0::smallint) AS \"onboarding_last_step!\",
                    s.onboarding_completed_at,
                    COALESCE(s.tours_seen, '{}') AS \"tours_seen!\",
                    ARRAY(SELECT n.kind FROM barras.notification_preferences n
                          WHERE n.user_id = p.user_id AND n.enabled) AS \"notifications_on!\",
                    ARRAY(SELECT n.kind FROM barras.notification_preferences n
                          WHERE n.user_id = p.user_id AND NOT n.enabled) AS \"notifications_off!\"
             FROM (SELECT $1::uuid AS user_id) p
             LEFT JOIN barras.user_settings s ON s.user_id = p.user_id",
            user.as_uuid(),
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)?;
        Settings::try_from(row)
    }

    async fn set_display_currency(
        &self,
        user: UserId,
        currency: Option<Currency>,
        now: OffsetDateTime,
    ) -> Result<Settings, SettingsError> {
        // `None` writes null, which clears the currency kept.
        let row = sqlx::query_as!(
            SettingsRow,
            "INSERT INTO barras.user_settings AS s (user_id, display_currency, created_at, updated_at)
             VALUES ($1, $2, $3, $3)
             ON CONFLICT (user_id) DO UPDATE
             SET display_currency = excluded.display_currency, updated_at = excluded.updated_at
             RETURNING s.display_currency, s.language, s.home_period, s.time_zone, s.onboarding_last_step,
                       s.onboarding_completed_at, s.tours_seen,
                       ARRAY(SELECT n.kind FROM barras.notification_preferences n
                             WHERE n.user_id = s.user_id AND n.enabled) AS \"notifications_on!\",
                       ARRAY(SELECT n.kind FROM barras.notification_preferences n
                             WHERE n.user_id = s.user_id AND NOT n.enabled) AS \"notifications_off!\"",
            user.as_uuid(),
            currency.as_ref().map(Currency::as_str),
            now,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)?;
        Settings::try_from(row)
    }

    async fn set_language(
        &self,
        user: UserId,
        language: Option<Language>,
        now: OffsetDateTime,
    ) -> Result<Settings, SettingsError> {
        // `None` writes null, which leaves the app to follow the phone's language.
        let row = sqlx::query_as!(
            SettingsRow,
            "INSERT INTO barras.user_settings AS s (user_id, language, created_at, updated_at)
             VALUES ($1, $2, $3, $3)
             ON CONFLICT (user_id) DO UPDATE
             SET language = excluded.language, updated_at = excluded.updated_at
             RETURNING s.display_currency, s.language, s.home_period, s.time_zone, s.onboarding_last_step,
                       s.onboarding_completed_at, s.tours_seen,
                       ARRAY(SELECT n.kind FROM barras.notification_preferences n
                             WHERE n.user_id = s.user_id AND n.enabled) AS \"notifications_on!\",
                       ARRAY(SELECT n.kind FROM barras.notification_preferences n
                             WHERE n.user_id = s.user_id AND NOT n.enabled) AS \"notifications_off!\"",
            user.as_uuid(),
            language.map(Language::code),
            now,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)?;
        Settings::try_from(row)
    }

    async fn set_home_period(
        &self,
        user: UserId,
        period: Option<HomePeriod>,
        now: OffsetDateTime,
    ) -> Result<Settings, SettingsError> {
        // `None` writes null, which leaves Home on its default period.
        let row = sqlx::query_as!(
            SettingsRow,
            "INSERT INTO barras.user_settings AS s (user_id, home_period, created_at, updated_at)
             VALUES ($1, $2, $3, $3)
             ON CONFLICT (user_id) DO UPDATE
             SET home_period = excluded.home_period, updated_at = excluded.updated_at
             RETURNING s.display_currency, s.language, s.home_period, s.time_zone, s.onboarding_last_step,
                       s.onboarding_completed_at, s.tours_seen,
                       ARRAY(SELECT n.kind FROM barras.notification_preferences n
                             WHERE n.user_id = s.user_id AND n.enabled) AS \"notifications_on!\",
                       ARRAY(SELECT n.kind FROM barras.notification_preferences n
                             WHERE n.user_id = s.user_id AND NOT n.enabled) AS \"notifications_off!\"",
            user.as_uuid(),
            period.map(HomePeriod::code),
            now,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)?;
        Settings::try_from(row)
    }

    async fn set_time_zone(
        &self,
        user: UserId,
        time_zone: Option<TimeZone>,
        now: OffsetDateTime,
    ) -> Result<Settings, SettingsError> {
        // `None` writes null, which leaves the months in the default zone. The same statement asks
        // whether the name exists, so one that does not inserts no row and answers none.
        let row = sqlx::query_as!(
            SettingsRow,
            "INSERT INTO barras.user_settings AS s (user_id, time_zone, created_at, updated_at)
             SELECT $1, $2::text, $3, $3
             WHERE $2::text IS NULL
                OR EXISTS (SELECT 1 FROM pg_timezone_names z WHERE z.name = $2::text)
             ON CONFLICT (user_id) DO UPDATE
             SET time_zone = excluded.time_zone, updated_at = excluded.updated_at
             RETURNING s.display_currency, s.language, s.home_period, s.time_zone, s.onboarding_last_step,
                       s.onboarding_completed_at, s.tours_seen,
                       ARRAY(SELECT n.kind FROM barras.notification_preferences n
                             WHERE n.user_id = s.user_id AND n.enabled) AS \"notifications_on!\",
                       ARRAY(SELECT n.kind FROM barras.notification_preferences n
                             WHERE n.user_id = s.user_id AND NOT n.enabled) AS \"notifications_off!\"",
            user.as_uuid(),
            time_zone.as_ref().map(TimeZone::as_str),
            now,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(database)?
        .ok_or(SettingsError::TimeZoneUnknown)?;
        Settings::try_from(row)
    }

    async fn mark_tour_seen(
        &self,
        user: UserId,
        tour: Tour,
        now: OffsetDateTime,
    ) -> Result<(), SettingsError> {
        // The test of the list sits in the update's WHERE, so a tour held already changes
        // nothing; and since the update reads the row as it stands once a concurrent mark has
        // committed, two marks of one tour at once keep it once.
        sqlx::query!(
            "INSERT INTO barras.user_settings AS s (user_id, tours_seen, created_at, updated_at)
             VALUES ($1, ARRAY[$2::text], $3, $3)
             ON CONFLICT (user_id) DO UPDATE
             SET tours_seen = array_append(s.tours_seen, $2::text), updated_at = excluded.updated_at
             WHERE NOT ($2::text = ANY (s.tours_seen))",
            user.as_uuid(),
            tour.code(),
            now,
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn set_notification(
        &self,
        user: UserId,
        kind: NotificationKind,
        enabled: bool,
    ) -> Result<Settings, SettingsError> {
        sqlx::query!(
            "INSERT INTO barras.notification_preferences (user_id, kind, enabled)
             VALUES ($1, $2, $3)
             ON CONFLICT (user_id, kind) DO UPDATE SET enabled = excluded.enabled",
            user.as_uuid(),
            kind.code(),
            enabled,
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        self.read(user).await
    }
}

/// A row of `barras.user_settings`, without its key and its times, which no setting holds, with
/// the kinds of `barras.notification_preferences` the person turned on and those they turned off.
struct SettingsRow {
    display_currency: Option<String>,
    language: Option<String>,
    home_period: Option<String>,
    time_zone: Option<String>,
    onboarding_last_step: i16,
    onboarding_completed_at: Option<OffsetDateTime>,
    tours_seen: Vec<String>,
    notifications_on: Vec<String>,
    notifications_off: Vec<String>,
}

impl From<Settings> for SettingsRow {
    fn from(settings: Settings) -> Self {
        let kinds = |enabled: bool| {
            settings
                .notifications
                .choices()
                .filter(|(_, on)| *on == enabled)
                .map(|(kind, _)| kind.code().to_owned())
                .collect()
        };
        Self {
            notifications_on: kinds(true),
            notifications_off: kinds(false),
            display_currency: settings
                .display_currency
                .map(|currency| currency.as_str().to_owned()),
            language: settings.language.map(|language| language.code().to_owned()),
            home_period: settings.home_period.map(|period| period.code().to_owned()),
            time_zone: settings.time_zone.map(|zone| zone.as_str().to_owned()),
            onboarding_last_step: i16::from(settings.progress.last_step()),
            onboarding_completed_at: settings.progress.completed_at(),
            tours_seen: settings
                .tours_seen
                .into_iter()
                .map(|tour| tour.code().to_owned())
                .collect(),
        }
    }
}

impl TryFrom<SettingsRow> for Settings {
    type Error = SettingsError;

    fn try_from(row: SettingsRow) -> Result<Self, Self::Error> {
        let unreadable = || StoreError::Unreadable { table: TABLE };
        let last_step = u8::try_from(row.onboarding_last_step).map_err(|_| unreadable())?;
        // A code is read as a stored answer is, so a retired one still reads; and a currency by
        // its shape alone, never against the list a person picks from, so one the table lists
        // and the list lacks still reads.
        Ok(Self {
            display_currency: row
                .display_currency
                .as_deref()
                .map(Currency::new)
                .transpose()
                .map_err(|_| unreadable())?,
            language: row
                .language
                .as_deref()
                .map(fixed_code::read::<Language>)
                .transpose()
                .map_err(|_| unreadable())?,
            home_period: row
                .home_period
                .as_deref()
                .map(fixed_code::read::<HomePeriod>)
                .transpose()
                .map_err(|_| unreadable())?,
            time_zone: row
                .time_zone
                .as_deref()
                .map(TimeZone::parse)
                .transpose()
                .map_err(|_| unreadable())?,
            tours_seen: row
                .tours_seen
                .iter()
                .map(String::as_str)
                .map(fixed_code::read::<Tour>)
                .collect::<Result<_, _>>()
                .map_err(|_| unreadable())?,
            progress: Progress::new(last_step, row.onboarding_completed_at)
                .map_err(|_| unreadable())?,
            notifications: notifications(&row.notifications_on, &row.notifications_off)?,
        })
    }
}

/// The switches a person moved, from the kinds they turned on and those they turned off. A code is
/// read as the other columns' are, so a retired kind still reads.
fn notifications(on: &[String], off: &[String]) -> Result<Notifications, SettingsError> {
    let on = on.iter().map(|code| (code, true));
    let off = off.iter().map(|code| (code, false));
    let choices = on
        .chain(off)
        .map(|(code, enabled)| Ok((fixed_code::read::<NotificationKind>(code)?, enabled)))
        .collect::<Result<Vec<_>, fixed_code::CodeError>>()
        .map_err(|_| StoreError::Unreadable { table: PREFERENCES })?;
    Ok(Notifications::from_choices(choices))
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn completed() -> Progress {
        let at = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        Progress::new(7, Some(at)).unwrap()
    }

    fn madrid() -> TimeZone {
        TimeZone::parse("Europe/Madrid").unwrap()
    }

    fn every_setting() -> Settings {
        Settings {
            display_currency: Some(Currency::EUR),
            language: Some(Language::En),
            home_period: Some(HomePeriod::ThirtyDays),
            time_zone: Some(madrid()),
            tours_seen: vec![Tour::Markets, Tour::Home],
            progress: completed(),
            notifications: Notifications::from_choices([
                (NotificationKind::Goals, false),
                (NotificationKind::Trends, true),
                (NotificationKind::PriceAlerts, false),
            ]),
        }
    }

    fn unreadable(table: &str) -> impl Fn(fn(&mut SettingsRow)) {
        move |breaks| {
            let mut row = SettingsRow::from(every_setting());
            breaks(&mut row);
            let error = Settings::try_from(row).unwrap_err();
            assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            let expected = format!("a row of barras.{table} cannot be read");
            assert_eq!(cause, Some(expected));
        }
    }

    #[test]
    fn settings_with_every_setting_round_trip_through_their_row() {
        let row = SettingsRow::from(every_setting());
        assert_eq!(row.display_currency.as_deref(), Some("EUR"));
        assert_eq!(row.language.as_deref(), Some("en"));
        assert_eq!(row.home_period.as_deref(), Some("thirty_days"));
        assert_eq!(row.time_zone.as_deref(), Some("Europe/Madrid"));
        assert_eq!(row.onboarding_last_step, 7);
        assert_eq!(row.onboarding_completed_at, completed().completed_at());
        assert_eq!(row.tours_seen, ["markets", "home"]);
        assert_eq!(row.notifications_on, ["trends"]);
        assert_eq!(row.notifications_off, ["price_alerts", "goals"]);
        assert_eq!(Settings::try_from(row).unwrap(), every_setting());
    }

    #[test]
    fn the_settings_of_a_new_person_round_trip_through_a_row_of_nulls() {
        let row = SettingsRow::from(Settings::new_person());
        assert_eq!(
            (
                row.display_currency.as_deref(),
                row.language.as_deref(),
                row.home_period.as_deref(),
                row.time_zone.as_deref()
            ),
            (None, None, None, None)
        );
        assert_eq!(row.onboarding_last_step, 0);
        assert_eq!(row.onboarding_completed_at, None);
        assert!(row.tours_seen.is_empty());
        assert!(row.notifications_on.is_empty() && row.notifications_off.is_empty());
        assert_eq!(Settings::try_from(row).unwrap(), Settings::new_person());
    }

    #[test]
    fn each_setting_alone_round_trips_through_its_row() {
        let new_person = Settings::new_person;
        let each = [
            Settings {
                display_currency: Some(Currency::VES),
                ..new_person()
            },
            Settings {
                language: Some(Language::Es),
                ..new_person()
            },
            Settings {
                home_period: Some(HomePeriod::SevenDays),
                ..new_person()
            },
            Settings {
                time_zone: Some(madrid()),
                ..new_person()
            },
            Settings {
                tours_seen: vec![Tour::Goals],
                ..new_person()
            },
            Settings {
                progress: Progress::new(3, None).unwrap(),
                ..new_person()
            },
            Settings {
                progress: completed(),
                ..new_person()
            },
            Settings {
                notifications: Notifications::from_choices([(NotificationKind::News, false)]),
                ..new_person()
            },
            Settings {
                notifications: Notifications::from_choices([(NotificationKind::News, true)]),
                ..new_person()
            },
        ];
        for settings in each {
            let row = SettingsRow::from(settings.clone());
            assert_eq!(Settings::try_from(row).unwrap(), settings);
        }
    }

    #[test]
    fn a_stored_currency_the_list_lacks_reads() {
        let row = SettingsRow {
            display_currency: Some("GBP".to_owned()),
            ..SettingsRow::from(Settings::new_person())
        };
        let settings = Settings::try_from(row).unwrap();
        assert_eq!(
            settings.display_currency,
            Some(Currency::new("GBP").unwrap())
        );
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut SettingsRow); 9] = [
            |row| row.display_currency = Some("eur".to_owned()),
            |row| row.language = Some("fr".to_owned()),
            |row| row.home_period = Some("one_year".to_owned()),
            |row| row.tours_seen = vec!["home".to_owned(), "shop".to_owned()],
            |row| row.tours_seen = vec!["Home".to_owned()],
            |row| row.onboarding_last_step = 8,
            |row| row.onboarding_last_step = -1,
            |row| row.onboarding_last_step = i16::MAX,
            |row| row.onboarding_last_step = 0,
        ];
        broken.into_iter().for_each(unreadable("user_settings"));
    }

    #[test]
    fn a_switch_whose_code_is_no_kind_is_an_unreadable_preference() {
        let broken: [fn(&mut SettingsRow); 3] = [
            |row| row.notifications_on.push("chat".to_owned()),
            |row| row.notifications_off.push("News".to_owned()),
            |row| row.notifications_on.push(String::new()),
        ];
        broken
            .into_iter()
            .for_each(unreadable("notification_preferences"));
    }
}
