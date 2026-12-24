//! What settings keeps in Postgres, against a real one in a container of each test's own: the
//! currencies, equal to the list in code; a person's settings, read before any write, written one
//! setting at a time at the times given, each period of Home read back as written, a time
//! zone only when Postgres holds its name, and the tours they have seen, each held once; their
//! onboarding, each step's answer read back, its progress only ever moving up, under a lock that
//! two saves at once wait for, and its first finish kept; the CHECKs, equal to the catalogs in
//! code and to the rules of the domain's types; the rows gone with their account; and every
//! failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{
    DatabaseUrl, OnboardingRepository, Pools, SettingsRepository, migrate,
};
use barras_kernel::currencies::CURRENCIES;
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{AppError, Currency, Institution, TimeZone, UserId};
use barras_settings::domain::budget_plan::{BudgetPlan, Split};
use barras_settings::domain::crypto::Crypto;
use barras_settings::domain::expense_kind::ExpenseKind;
use barras_settings::domain::fixed_expenses::FixedExpenses;
use barras_settings::domain::goal::Goal;
use barras_settings::domain::home_period::HomePeriod;
use barras_settings::domain::income::Income;
use barras_settings::domain::language::Language;
use barras_settings::domain::notification_kind::NotificationKind;
use barras_settings::domain::notifications::Notifications;
use barras_settings::domain::onboarding::Onboarding;
use barras_settings::domain::picks::{Goals, Picks};
use barras_settings::domain::plan_choice::PlanChoice;
use barras_settings::domain::progress::Progress;
use barras_settings::domain::settings::Settings;
use barras_settings::domain::step::{Preferences, StepAnswer};
use barras_settings::domain::stock_interest::StockInterest;
use barras_settings::domain::tour::Tour;
use barras_settings::ports::{OnboardingStore, SettingsStore};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

struct Stored {
    container: PostgresContainer,
    settings: SettingsRepository,
    onboarding: OnboardingRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
        Self {
            settings: SettingsRepository::new(&pools),
            onboarding: OnboardingRepository::new(&pools),
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    /// An account with nothing else: no identity, consent or session, whose rows would keep it
    /// from being deleted.
    async fn user(&self, n: u128) -> UserId {
        let id = Uuid::from_u128(0x0190_0000_0000_7000_8000_0000_0000_0000 + n);
        sqlx::query(
            "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ($1, $2, 'trader', now())",
        )
        .bind(id)
        .bind(format!("person{n}@example.com"))
        .execute(&mut self.connect().await)
        .await
        .unwrap();
        UserId::from_uuid(id)
    }

    /// A row of settings for `user`, made by a write that skips the repository.
    async fn row(&self, user: UserId) {
        sqlx::query(
            "INSERT INTO barras.user_settings (user_id, created_at, updated_at) \
             VALUES ($1, now(), now())",
        )
        .bind(user.as_uuid())
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// An empty financial profile for `user`, made by a write that skips the repository.
    async fn profile(&self, user: UserId) {
        sqlx::query(
            "INSERT INTO barras.financial_profiles (user_id, created_at, updated_at) \
             VALUES ($1, now(), now())",
        )
        .bind(user.as_uuid())
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// When the person's row was made and last changed.
    async fn times(&self, user: UserId) -> (OffsetDateTime, OffsetDateTime) {
        sqlx::query_as("SELECT created_at, updated_at FROM barras.user_settings WHERE user_id = $1")
            .bind(user.as_uuid())
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// When the person's financial profile was made and last changed.
    async fn profile_times(&self, user: UserId) -> (OffsetDateTime, OffsetDateTime) {
        sqlx::query_as(
            "SELECT created_at, updated_at FROM barras.financial_profiles WHERE user_id = $1",
        )
        .bind(user.as_uuid())
        .fetch_one(&mut self.connect().await)
        .await
        .unwrap()
    }

    /// How many switches the person has in `barras.notification_preferences`.
    async fn switches(&self, user: UserId) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM barras.notification_preferences WHERE user_id = $1",
        )
        .bind(user.as_uuid())
        .fetch_one(&mut self.connect().await)
        .await
        .unwrap()
    }

    /// How many rows the person has in `barras.user_settings` and `barras.financial_profiles`.
    async fn rows(&self, user: UserId) -> (i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT count(*) FROM barras.user_settings WHERE user_id = $1), \
                    (SELECT count(*) FROM barras.financial_profiles WHERE user_id = $1)",
        )
        .bind(user.as_uuid())
        .fetch_one(&mut self.connect().await)
        .await
        .unwrap()
    }

    /// Returns once `sessions` sessions of the database wait for a lock, polled from a connection
    /// of its own, which sees each poll afresh.
    async fn waiting_for_a_lock(&self, sessions: i64) {
        let mut watcher = self.connect().await;
        let mut waiting = 0;
        for _ in 0..500 {
            waiting = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .fetch_one(&mut watcher)
            .await
            .unwrap();
            if waiting == sessions {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(waiting, sessions, "the sessions waiting for a lock");
    }

    /// Lists `gbp`, a code no currency has, in `barras.currencies`, which takes it only once the
    /// CHECK that keeps a code to `Currency::new`'s shape is gone: so that a row can hold a
    /// currency its type refuses.
    async fn list_a_code_no_currency_has(&self) {
        let mut connection = self.connect().await;
        sqlx::query("ALTER TABLE barras.currencies DROP CONSTRAINT currencies_code_check")
            .execute(&mut connection)
            .await
            .unwrap();
        sqlx::query("INSERT INTO barras.currencies (code, position) VALUES ('gbp', 5)")
            .execute(&mut connection)
            .await
            .unwrap();
    }

    /// Asserts that a write passed and that the person's rows still read, as every row the tables
    /// take must: a row its mapper refuses would answer 503 to that person for good.
    async fn passed(&self, written: Option<(String, String)>, user: UserId, what: &str) {
        assert_eq!(written, None, "{what}");
        self.onboarding.read(user).await.unwrap();
    }

    /// Runs `statement` with `user` as its one parameter; answers as `write` does.
    async fn run(&self, statement: &'static str, user: UserId) -> Option<(String, String)> {
        let written = sqlx::query(statement)
            .bind(user.as_uuid())
            .execute(&mut self.connect().await)
            .await;
        refusal(written.err()?)
    }

    /// Runs `statement` with `value` and `user`; answers the SQLSTATE and the constraint of its
    /// refusal, or `None` when it passed.
    async fn write<V>(
        &self,
        statement: &'static str,
        value: V,
        user: UserId,
    ) -> Option<(String, String)>
    where
        V: sqlx::Encode<'static, sqlx::Postgres> + sqlx::Type<sqlx::Postgres>,
    {
        let written = sqlx::query(statement)
            .bind(value)
            .bind(user.as_uuid())
            .execute(&mut self.connect().await)
            .await;
        refusal(written.err()?)
    }
}

/// The SQLSTATE and the constraint of a statement's refusal.
fn refusal(refused: sqlx::Error) -> Option<(String, String)> {
    let refusal = refused.as_database_error().unwrap();
    Some((
        refusal.code().unwrap().into_owned(),
        refusal.constraint().unwrap().to_owned(),
    ))
}

/// A time `minutes` after a fixed one, in whole seconds, which Postgres keeps exactly.
fn at(minutes: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap() + Duration::minutes(minutes)
}

fn zone(name: &str) -> TimeZone {
    TimeZone::parse(name).unwrap()
}

fn refused_by(constraint: &str) -> Option<(String, String)> {
    Some(("23514".to_owned(), constraint.to_owned()))
}

#[tokio::test]
async fn the_currencies_table_holds_the_list_in_code_in_its_order() {
    let stored = Stored::start().await;

    let codes: Vec<String> =
        sqlx::query_scalar("SELECT code FROM barras.currencies ORDER BY position")
            .fetch_all(&mut stored.connect().await)
            .await
            .unwrap();

    let listed: Vec<&str> = CURRENCIES.iter().map(Currency::as_str).collect();
    assert_eq!(codes, listed);
}

#[tokio::test]
async fn a_person_with_no_row_reads_the_settings_of_a_new_person() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    let settings = stored.settings.read(user).await.unwrap();

    assert_eq!(settings, Settings::new_person());
}

#[tokio::test]
async fn each_setting_written_leaves_the_other_as_it_was() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    let with_language = stored
        .settings
        .set_language(user, Some(Language::En), at(0))
        .await
        .unwrap();
    assert_eq!(
        with_language,
        Settings {
            language: Some(Language::En),
            ..Settings::new_person()
        }
    );
    stored
        .settings
        .mark_tour_seen(user, Tour::News, at(0))
        .await
        .unwrap();

    stored
        .settings
        .set_display_currency(user, Some(Currency::EUR), at(0))
        .await
        .unwrap();
    stored
        .settings
        .set_time_zone(user, Some(zone("Europe/Madrid")), at(0))
        .await
        .unwrap();
    let with_all = stored
        .settings
        .set_home_period(user, Some(HomePeriod::SevenDays), at(0))
        .await
        .unwrap();
    let expected = Settings {
        display_currency: Some(Currency::EUR),
        language: Some(Language::En),
        home_period: Some(HomePeriod::SevenDays),
        time_zone: Some(zone("Europe/Madrid")),
        tours_seen: vec![Tour::News],
        ..Settings::new_person()
    };
    assert_eq!(with_all, expected);
    assert_eq!(stored.settings.read(user).await.unwrap(), expected);

    let without_language = stored
        .settings
        .set_language(user, None, at(0))
        .await
        .unwrap();
    assert_eq!(
        without_language,
        Settings {
            language: None,
            ..expected.clone()
        }
    );
    let without_currency = stored
        .settings
        .set_display_currency(user, None, at(0))
        .await
        .unwrap();
    assert_eq!(
        without_currency,
        Settings {
            home_period: Some(HomePeriod::SevenDays),
            time_zone: Some(zone("Europe/Madrid")),
            tours_seen: vec![Tour::News],
            ..Settings::new_person()
        }
    );
    let without_period = stored
        .settings
        .set_home_period(user, None, at(0))
        .await
        .unwrap();
    assert_eq!(
        without_period,
        Settings {
            time_zone: Some(zone("Europe/Madrid")),
            tours_seen: vec![Tour::News],
            ..Settings::new_person()
        }
    );
    let without_zone = stored
        .settings
        .set_time_zone(user, None, at(0))
        .await
        .unwrap();
    assert_eq!(
        without_zone,
        Settings {
            tours_seen: vec![Tour::News],
            ..Settings::new_person()
        }
    );
    assert_eq!(stored.settings.read(user).await.unwrap(), without_zone);
}

#[tokio::test]
async fn a_person_s_first_write_makes_their_row_with_nothing_else_set() {
    let stored = Stored::start().await;
    let (by_currency, by_tour, by_period) = (
        stored.user(1).await,
        stored.user(2).await,
        stored.user(3).await,
    );

    let currency = stored
        .settings
        .set_display_currency(by_currency, Some(Currency::COP), at(0))
        .await
        .unwrap();
    let period = stored
        .settings
        .set_home_period(by_period, Some(HomePeriod::ThirtyDays), at(0))
        .await
        .unwrap();
    stored
        .settings
        .mark_tour_seen(by_tour, Tour::Home, at(0))
        .await
        .unwrap();

    assert_eq!(
        currency,
        Settings {
            display_currency: Some(Currency::COP),
            ..Settings::new_person()
        }
    );
    assert_eq!(
        period,
        Settings {
            home_period: Some(HomePeriod::ThirtyDays),
            ..Settings::new_person()
        }
    );
    assert_eq!(
        stored.settings.read(by_tour).await.unwrap(),
        Settings {
            tours_seen: vec![Tour::Home],
            ..Settings::new_person()
        }
    );
}

#[tokio::test]
async fn a_first_write_stores_both_times_given_and_a_later_one_moves_the_last_change_alone() {
    let stored = Stored::start().await;
    let (by_currency, by_language, by_tour, by_period, by_zone) = (
        stored.user(1).await,
        stored.user(2).await,
        stored.user(3).await,
        stored.user(4).await,
        stored.user(5).await,
    );
    let settings = &stored.settings;

    // Each upsert is its own statement, so each is pinned on its insert and on its conflict.
    settings
        .set_display_currency(by_currency, Some(Currency::COP), at(0))
        .await
        .unwrap();
    settings
        .set_language(by_language, Some(Language::Es), at(1))
        .await
        .unwrap();
    settings
        .mark_tour_seen(by_tour, Tour::Home, at(2))
        .await
        .unwrap();
    settings
        .set_home_period(by_period, Some(HomePeriod::SevenDays), at(3))
        .await
        .unwrap();
    settings
        .set_time_zone(by_zone, Some(zone("Europe/Madrid")), at(4))
        .await
        .unwrap();
    assert_eq!(stored.times(by_currency).await, (at(0), at(0)));
    assert_eq!(stored.times(by_language).await, (at(1), at(1)));
    assert_eq!(stored.times(by_tour).await, (at(2), at(2)));
    assert_eq!(stored.times(by_period).await, (at(3), at(3)));
    assert_eq!(stored.times(by_zone).await, (at(4), at(4)));

    settings
        .set_display_currency(by_currency, None, at(10))
        .await
        .unwrap();
    settings
        .set_language(by_language, None, at(11))
        .await
        .unwrap();
    settings
        .mark_tour_seen(by_tour, Tour::News, at(12))
        .await
        .unwrap();
    settings
        .set_home_period(by_period, None, at(13))
        .await
        .unwrap();
    settings.set_time_zone(by_zone, None, at(14)).await.unwrap();
    assert_eq!(stored.times(by_currency).await, (at(0), at(10)));
    assert_eq!(stored.times(by_language).await, (at(1), at(11)));
    assert_eq!(stored.times(by_tour).await, (at(2), at(12)));
    assert_eq!(stored.times(by_period).await, (at(3), at(13)));
    assert_eq!(stored.times(by_zone).await, (at(4), at(14)));

    // A tour held already changes nothing, the time of the last change included.
    settings
        .mark_tour_seen(by_tour, Tour::Home, at(20))
        .await
        .unwrap();
    assert_eq!(stored.times(by_tour).await, (at(2), at(12)));
}

#[tokio::test]
async fn a_tour_marked_twice_is_kept_once_in_the_order_first_marked() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    for tour in [Tour::Markets, Tour::Home, Tour::Markets] {
        stored
            .settings
            .mark_tour_seen(user, tour, at(0))
            .await
            .unwrap();
    }

    let settings = stored.settings.read(user).await.unwrap();
    assert_eq!(settings.tours_seen, [Tour::Markets, Tour::Home]);
}

#[tokio::test]
async fn a_tour_marked_by_two_callers_at_once_is_kept_once() {
    let stored = Stored::start().await;
    let (fresh, existing) = (stored.user(1).await, stored.user(2).await);
    stored.row(existing).await;

    for user in [fresh, existing] {
        let (first, second) = tokio::join!(
            stored.settings.mark_tour_seen(user, Tour::Goals, at(0)),
            stored.settings.mark_tour_seen(user, Tour::Goals, at(0)),
        );
        first.unwrap();
        second.unwrap();

        let settings = stored.settings.read(user).await.unwrap();
        assert_eq!(settings.tours_seen, [Tour::Goals]);
    }
}

#[tokio::test]
async fn every_code_of_language_passes_its_check_and_one_outside_it_is_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.row(user).await;
    let statement = "UPDATE barras.user_settings SET language = $1 WHERE user_id = $2";

    for language in Language::ALL {
        let code = language.code();
        assert_eq!(stored.write(statement, code, user).await, None, "{code}");
    }
    for outside in ["fr", "ES", ""] {
        assert_eq!(
            stored.write(statement, outside, user).await,
            refused_by("user_settings_language_check"),
            "{outside:?}"
        );
    }
}

#[tokio::test]
async fn every_code_of_home_period_passes_its_check_and_one_outside_it_is_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.row(user).await;
    let statement = "UPDATE barras.user_settings SET home_period = $1 WHERE user_id = $2";

    for period in HomePeriod::ALL {
        let code = period.code();
        assert_eq!(stored.write(statement, code, user).await, None, "{code}");
    }
    for outside in ["one_year", "ONE_DAY", ""] {
        assert_eq!(
            stored.write(statement, outside, user).await,
            refused_by("user_settings_home_period_check"),
            "{outside:?}"
        );
    }
}

#[tokio::test]
async fn every_period_of_home_is_read_back_as_written() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    for period in HomePeriod::ALL {
        let written = stored
            .settings
            .set_home_period(user, Some(*period), at(0))
            .await
            .unwrap();
        let read = stored.settings.read(user).await.unwrap();
        assert_eq!(written.home_period, Some(*period));
        assert_eq!(read.home_period, Some(*period));
    }
}

#[tokio::test]
async fn a_name_postgres_does_not_hold_is_refused_and_changes_nothing() {
    let stored = Stored::start().await;
    let (fresh, existing) = (stored.user(1).await, stored.user(2).await);
    let settings = &stored.settings;
    settings
        .set_time_zone(existing, Some(zone("Europe/Madrid")), at(0))
        .await
        .unwrap();

    // The last four are abbreviations too, which `AT TIME ZONE` reads as an offset with no summer
    // time; the image of `compose.yaml` holds no zone of those names.
    for name in [
        "Mars/Olympus",
        "america/bogota",
        "GMT+99",
        "CET",
        "EET",
        "MET",
        "WET",
    ] {
        for user in [fresh, existing] {
            let refused = settings.set_time_zone(user, Some(zone(name)), at(1)).await;
            assert_eq!(refused.unwrap_err().code(), "TIME_ZONE_UNKNOWN", "{name}");
        }
    }

    assert_eq!(stored.rows(fresh).await, (0, 0));
    assert_eq!(stored.times(existing).await, (at(0), at(0)));
    let kept = settings.read(existing).await.unwrap();
    assert_eq!(kept.time_zone, Some(zone("Europe/Madrid")));
}

// The type takes every name a phone may send, and the default is one a save would take.
#[tokio::test]
async fn every_name_postgres_holds_is_in_the_shape_of_the_type_the_default_included() {
    let stored = Stored::start().await;

    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM pg_timezone_names")
        .fetch_all(&mut stored.connect().await)
        .await
        .unwrap();

    for name in &names {
        assert!(TimeZone::parse(name).is_ok(), "{name}");
    }
    assert!(names.iter().any(|name| name == TimeZone::DEFAULT.as_str()));
}

// `AT TIME ZONE` takes a name for an abbreviation first, whose offset never changes: a zone with a
// summer time and such a name would count a month from the wrong midnight. An image that brings one
// back fails here, and the save has to refuse it.
#[tokio::test]
async fn no_zone_postgres_holds_is_also_an_abbreviation_but_the_two_that_never_change() {
    let stored = Stored::start().await;

    let both: Vec<String> = sqlx::query_scalar(
        "SELECT z.name FROM pg_timezone_names z \
         WHERE lower(z.name) IN (SELECT lower(abbrev) FROM pg_timezone_abbrevs) ORDER BY z.name",
    )
    .fetch_all(&mut stored.connect().await)
    .await
    .unwrap();

    assert_eq!(both, ["GMT", "UTC"]);
}

#[tokio::test]
async fn the_check_of_time_zone_is_the_shape_of_its_type() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.row(user).await;
    let statement = "UPDATE barras.user_settings SET time_zone = $1 WHERE user_id = $2";

    for name in [
        "America/Port-au-Prince".to_owned(),
        "America/Argentina/Buenos_Aires".to_owned(),
        "Etc/GMT+5".to_owned(),
        "Z".to_owned(),
        "a".repeat(64),
        String::new(),
        "a".repeat(65),
        "America/Bogotá".to_owned(),
        "America Bogota".to_owned(),
        "America/Bogota\n".to_owned(),
        "America.Bogota".to_owned(),
    ] {
        let expected = match TimeZone::parse(&name) {
            Ok(_) => None,
            Err(_) => refused_by("user_settings_time_zone_check"),
        };
        let written = stored.write(statement, name.clone(), user).await;
        assert_eq!(written, expected, "{name:?}");
    }
}

#[tokio::test]
async fn every_code_of_tour_passes_its_check_and_one_outside_it_is_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.row(user).await;
    let statement = "UPDATE barras.user_settings SET tours_seen = $1 WHERE user_id = $2";

    let every: Vec<String> = Tour::ALL
        .iter()
        .map(|tour| tour.code().to_owned())
        .collect();
    for tour in Tour::ALL {
        let code = vec![tour.code().to_owned()];
        assert_eq!(stored.write(statement, code, user).await, None);
    }
    assert_eq!(stored.write(statement, every.clone(), user).await, None);
    assert_eq!(
        stored.write(statement, Vec::<String>::new(), user).await,
        None
    );
    for outside in ["shop", "Home", ""] {
        let codes = [every.clone(), vec![outside.to_owned()]].concat();
        assert_eq!(
            stored.write(statement, codes, user).await,
            refused_by("user_settings_tours_seen_check"),
            "{outside:?}"
        );
    }
}

#[tokio::test]
async fn a_tour_list_holding_a_null_is_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.row(user).await;
    let statement = "UPDATE barras.user_settings SET tours_seen = $1 WHERE user_id = $2";

    // The mapper reads the list as `Vec<String>`, so a null in it would make every read of the
    // person's settings fail.
    for codes in [vec![None], vec![Some("home".to_owned()), None]] {
        assert_eq!(
            stored.write(statement, codes.clone(), user).await,
            refused_by("user_settings_tours_seen_check"),
            "{codes:?}"
        );
    }
}

#[tokio::test]
async fn a_tour_list_of_another_shape_is_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.row(user).await;
    // The value is the list as Postgres writes it, so that a shape no bound list takes can be
    // written: two dimensions, or a first index other than 1. The mapper reads a list of one
    // dimension from index 1 alone.
    let statement =
        "UPDATE barras.user_settings SET tours_seen = $1::text::text[] WHERE user_id = $2";

    for list in [
        "{{home},{markets}}",
        "{{home,markets}}",
        "[0:0]={home}",
        "[2:3]={home,markets}",
    ] {
        assert_eq!(
            stored.write(statement, list, user).await,
            refused_by("user_settings_tours_seen_check"),
            "{list}"
        );
    }
    for list in ["{}", "{home,markets}"] {
        assert_eq!(stored.write(statement, list, user).await, None, "{list}");
    }
}

#[tokio::test]
async fn a_display_currency_off_the_list_and_a_code_not_iso_s_are_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.row(user).await;
    let statement = "UPDATE barras.user_settings SET display_currency = $1 WHERE user_id = $2";

    for currency in CURRENCIES {
        let code = currency.as_str();
        assert_eq!(stored.write(statement, code, user).await, None, "{code}");
    }
    assert_eq!(
        stored.write(statement, "GBP", user).await,
        Some((
            "23503".to_owned(),
            "user_settings_display_currency_fkey".to_owned()
        ))
    );

    for code in ["usd", "US", "USDT"] {
        let refused = sqlx::query("INSERT INTO barras.currencies (code, position) VALUES ($1, 9)")
            .bind(code)
            .execute(&mut stored.connect().await)
            .await
            .unwrap_err();
        let refusal = refused.as_database_error().unwrap();
        assert_eq!(refusal.code().as_deref(), Some("23514"), "{code:?}");
        assert_eq!(
            refusal.constraint(),
            Some("currencies_code_check"),
            "{code:?}"
        );
    }
}

#[tokio::test]
async fn a_last_step_outside_0_to_7_is_refused_and_so_is_a_completion_before_the_name() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.row(user).await;
    let step = "UPDATE barras.user_settings SET onboarding_last_step = $1 WHERE user_id = $2";
    let completion = "UPDATE barras.user_settings \
                      SET onboarding_completed_at = now(), onboarding_last_step = $1 \
                      WHERE user_id = $2";

    for last_step in 0..=7_i16 {
        assert_eq!(
            stored.write(step, last_step, user).await,
            None,
            "{last_step}"
        );
    }
    for last_step in [-1_i16, 8] {
        assert_eq!(
            stored.write(step, last_step, user).await,
            refused_by("user_settings_onboarding_last_step_check"),
            "{last_step}"
        );
    }

    assert_eq!(
        stored.write(completion, 0_i16, user).await,
        refused_by("user_settings_onboarding_completed_at_check")
    );
    assert_eq!(stored.write(completion, 1_i16, user).await, None);
}

#[tokio::test]
async fn deleting_the_account_deletes_its_settings() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored
        .settings
        .set_language(user, Some(Language::Es), at(0))
        .await
        .unwrap();
    stored
        .settings
        .set_notification(user, NotificationKind::News, true)
        .await
        .unwrap();

    sqlx::query("DELETE FROM barras.users WHERE id = $1")
        .bind(user.as_uuid())
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    let rows: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM barras.user_settings), \
                (SELECT count(*) FROM barras.notification_preferences)",
    )
    .fetch_one(&mut stored.connect().await)
    .await
    .unwrap();
    assert_eq!(rows, (0, 0));
}

#[tokio::test]
async fn a_stored_currency_the_table_lists_and_the_code_does_not_reads() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.row(user).await;
    stored.profile(user).await;
    // As a migration that lists a currency before the code that offers it is rolled out, or a
    // currency later dropped from the code's list, leaves it.
    let mut connection = stored.connect().await;
    sqlx::query("INSERT INTO barras.currencies (code, position) VALUES ('GBP', 5)")
        .execute(&mut connection)
        .await
        .unwrap();
    sqlx::query("UPDATE barras.user_settings SET display_currency = 'GBP' WHERE user_id = $1")
        .bind(user.as_uuid())
        .execute(&mut connection)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE barras.financial_profiles SET income_currency = 'GBP', net_income = 5 \
         WHERE user_id = $1",
    )
    .bind(user.as_uuid())
    .execute(&mut connection)
    .await
    .unwrap();

    let read = stored.settings.read(user).await.unwrap();
    let written = stored
        .settings
        .set_language(user, Some(Language::Es), at(0))
        .await
        .unwrap();
    let onboarding = stored.onboarding.read(user).await.unwrap();

    let gbp = Some(Currency::new("GBP").unwrap());
    assert_eq!(read.display_currency, gbp);
    assert_eq!(written.display_currency, gbp);
    assert_eq!(onboarding.preferences.display_currency, gbp);
    assert_eq!(onboarding.income.map(Income::currency), gbp);
}

#[tokio::test]
async fn a_row_its_types_refuse_answers_an_outage() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.row(user).await;
    stored.list_a_code_no_currency_has().await;
    sqlx::query("UPDATE barras.user_settings SET display_currency = 'gbp' WHERE user_id = $1")
        .bind(user.as_uuid())
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    let read = stored.settings.read(user).await.unwrap_err();
    let language = stored
        .settings
        .set_language(user, Some(Language::Es), at(0))
        .await
        .unwrap_err();
    let period = stored
        .settings
        .set_home_period(user, Some(HomePeriod::SevenDays), at(0))
        .await
        .unwrap_err();

    let time_zone = stored
        .settings
        .set_time_zone(user, Some(zone("Europe/Madrid")), at(0))
        .await
        .unwrap_err();

    for error in [read, language, period, time_zone] {
        assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("a row of barras.user_settings cannot be read")
        );
    }
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage_for_every_method() {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    let pools = Pools::new(
        "barras-api",
        &DatabaseUrl::parse(&url).unwrap(),
        &DatabaseUrl::parse(&url).unwrap(),
        NonZeroU32::new(4).unwrap(),
    );
    let settings = SettingsRepository::new(&pools);
    let onboarding = OnboardingRepository::new(&pools);
    let user = UserId::from_uuid(Uuid::from_u128(1));

    let (read, currency, language, period, time_zone, tour, switch) = tokio::join!(
        settings.read(user),
        settings.set_display_currency(user, Some(Currency::USD), at(0)),
        settings.set_language(user, Some(Language::En), at(0)),
        settings.set_home_period(user, Some(HomePeriod::OneDay), at(0)),
        settings.set_time_zone(user, Some(TimeZone::DEFAULT), at(0)),
        settings.mark_tour_seen(user, Tour::Home, at(0)),
        settings.set_notification(user, NotificationKind::Goals, false),
    );
    let (read_onboarding, step, named, completed) = tokio::join!(
        onboarding.read(user),
        onboarding.save_step(user, StepAnswer::Goals(None), at(0)),
        onboarding.mark_named(user, at(0)),
        onboarding.complete(user, at(0)),
    );

    let codes = [
        read.unwrap_err().code(),
        currency.unwrap_err().code(),
        language.unwrap_err().code(),
        period.unwrap_err().code(),
        time_zone.unwrap_err().code(),
        tour.unwrap_err().code(),
        switch.unwrap_err().code(),
        read_onboarding.unwrap_err().code(),
        step.unwrap_err().code(),
        named.unwrap_err().code(),
        completed.unwrap_err().code(),
    ];
    assert_eq!(codes, ["SETTINGS_UNAVAILABLE"; 11]);
}

/// Settings with the switches given, and nothing else set.
fn with_switches(switches: &[(NotificationKind, bool)]) -> Settings {
    Settings {
        notifications: Notifications::from_choices(switches.iter().copied()),
        ..Settings::new_person()
    }
}

#[tokio::test]
async fn a_switch_is_stored_and_read_back_by_a_person_with_no_row_of_settings() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    let answered = stored
        .settings
        .set_notification(user, NotificationKind::News, true)
        .await
        .unwrap();
    let read = stored.settings.read(user).await.unwrap();

    let expected = with_switches(&[(NotificationKind::News, true)]);
    assert_eq!(answered, expected);
    assert_eq!(read, expected);
    assert!(read.notifications.enabled(NotificationKind::News));
    assert_eq!(
        stored.rows(user).await,
        (0, 0),
        "a switch makes no row of settings"
    );
    assert_eq!(stored.switches(user).await, 1);
}

#[tokio::test]
async fn a_switch_moved_twice_keeps_one_row_with_the_last_choice() {
    let stored = Stored::start().await;
    let (user, other) = (stored.user(1).await, stored.user(2).await);
    let settings = &stored.settings;
    settings
        .set_notification(user, NotificationKind::Trends, false)
        .await
        .unwrap();
    settings
        .set_notification(user, NotificationKind::Goals, false)
        .await
        .unwrap();
    settings
        .set_notification(other, NotificationKind::Trends, false)
        .await
        .unwrap();

    let answered = settings
        .set_notification(user, NotificationKind::Trends, true)
        .await
        .unwrap();

    let expected = with_switches(&[
        (NotificationKind::Trends, true),
        (NotificationKind::Goals, false),
    ]);
    assert_eq!(answered, expected);
    assert_eq!(settings.read(user).await.unwrap(), expected);
    assert_eq!(stored.switches(user).await, 2);
    assert_eq!(
        settings.read(other).await.unwrap(),
        with_switches(&[(NotificationKind::Trends, false)])
    );
}

#[tokio::test]
async fn each_write_of_a_setting_answers_the_switches_and_leaves_them() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let settings = &stored.settings;
    settings
        .set_notification(user, NotificationKind::PriceAlerts, false)
        .await
        .unwrap();
    let switches = with_switches(&[(NotificationKind::PriceAlerts, false)]).notifications;

    let currency = settings
        .set_display_currency(user, Some(Currency::COP), at(0))
        .await
        .unwrap();
    let language = settings
        .set_language(user, Some(Language::En), at(1))
        .await
        .unwrap();
    let period = settings
        .set_home_period(user, Some(HomePeriod::SevenDays), at(2))
        .await
        .unwrap();
    let time_zone = settings
        .set_time_zone(user, Some(zone("Europe/Madrid")), at(2))
        .await
        .unwrap();
    settings
        .mark_tour_seen(user, Tour::Home, at(3))
        .await
        .unwrap();
    let read = settings.read(user).await.unwrap();

    for written in [currency, language, period, time_zone] {
        assert_eq!(written.notifications, switches);
    }
    assert_eq!(
        read,
        Settings {
            display_currency: Some(Currency::COP),
            language: Some(Language::En),
            home_period: Some(HomePeriod::SevenDays),
            time_zone: Some(zone("Europe/Madrid")),
            tours_seen: vec![Tour::Home],
            notifications: switches,
            ..Settings::new_person()
        }
    );
}

#[tokio::test]
async fn the_table_takes_every_kind_and_refuses_a_code_that_is_none() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let insert = "INSERT INTO barras.notification_preferences (user_id, kind, enabled) \
                  VALUES ($2, $1, true)";
    let (codes, outside) = catalog::<NotificationKind>();

    for code in codes {
        assert_eq!(stored.write(insert, code, user).await, None, "{code}");
    }
    for refused in [outside, "News", ""] {
        assert_eq!(
            stored.write(insert, refused, user).await,
            refused_by("notification_preferences_kind_check"),
            "{refused}"
        );
    }
    assert_eq!(
        stored.settings.read(user).await.unwrap(),
        with_switches(&[
            (NotificationKind::PriceAlerts, true),
            (NotificationKind::Trends, true),
            (NotificationKind::News, true),
            (NotificationKind::Goals, true),
        ])
    );
}

#[tokio::test]
async fn a_switch_of_an_account_that_is_gone_is_an_outage_and_stores_nothing() {
    let stored = Stored::start().await;
    let gone = UserId::from_uuid(Uuid::from_u128(1));

    let error = stored
        .settings
        .set_notification(gone, NotificationKind::News, true)
        .await
        .unwrap_err();

    assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
    assert_eq!(stored.switches(gone).await, 0);
}

#[tokio::test]
async fn a_switch_its_type_refuses_answers_an_outage() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let mut connection = stored.connect().await;
    sqlx::query(
        "ALTER TABLE barras.notification_preferences \
         DROP CONSTRAINT notification_preferences_kind_check",
    )
    .execute(&mut connection)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO barras.notification_preferences (user_id, kind, enabled) \
         VALUES ($1, 'chat', false)",
    )
    .bind(user.as_uuid())
    .execute(&mut connection)
    .await
    .unwrap();

    let read = stored.settings.read(user).await.unwrap_err();
    let language = stored
        .settings
        .set_language(user, Some(Language::Es), at(0))
        .await
        .unwrap_err();
    let switch = stored
        .settings
        .set_notification(user, NotificationKind::News, true)
        .await
        .unwrap_err();

    for error in [read, language, switch] {
        assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("a row of barras.notification_preferences cannot be read")
        );
    }
}

fn picks<T: PartialEq>(items: Vec<T>) -> Picks<T> {
    Picks::new(items).unwrap()
}

/// An amount in cents, as the API's money has at most two decimals.
fn cents(cents: i64) -> Decimal {
    Decimal::new(cents, 2)
}

/// An answer to each step from 2 to 7, in their order.
fn answers() -> [StepAnswer; 6] {
    [
        StepAnswer::Preferences(Preferences {
            display_currency: Some(Currency::USD),
            cryptos: Some(picks(vec![Crypto::Eth, Crypto::Btc])),
            stock_interest: Some(StockInterest::AlreadyInvest),
        }),
        StepAnswer::Institutions(Some(picks(vec![Institution::Nequi, Institution::Bbva]))),
        StepAnswer::Income(Some(
            Income::new(Currency::COP, cents(450_000_050), Some(cents(520_000_000))).unwrap(),
        )),
        StepAnswer::FixedExpenses(Some(
            FixedExpenses::new(
                picks(vec![ExpenseKind::Housing, ExpenseKind::Health]),
                Currency::COP,
                cents(180_000_000),
            )
            .unwrap(),
        )),
        StepAnswer::BudgetPlan(Some(
            PlanChoice::new(BudgetPlan::Custom, Some(50), Some(20), Some(30)).unwrap(),
        )),
        StepAnswer::Goals(Some(
            Goals::new(vec![Goal::GetOutOfDebt, Goal::SaveForGoal]).unwrap(),
        )),
    ]
}

/// The onboarding of a person who has given `answers`, at step `last_step`.
fn answered(last_step: u8, answers: &[StepAnswer]) -> Onboarding {
    let mut onboarding = Onboarding {
        progress: Progress::new(last_step, None).unwrap(),
        ..Onboarding::new_person()
    };
    for answer in answers.iter().cloned() {
        match answer {
            StepAnswer::Preferences(preferences) => onboarding.preferences = preferences,
            StepAnswer::Institutions(institutions) => onboarding.institutions = institutions,
            StepAnswer::Income(income) => onboarding.income = income,
            StepAnswer::FixedExpenses(expenses) => onboarding.fixed_expenses = expenses,
            StepAnswer::BudgetPlan(choice) => onboarding.budget_plan = choice,
            StepAnswer::Goals(goals) => onboarding.goals = goals,
        }
    }
    onboarding
}

#[tokio::test]
async fn each_step_s_answer_is_read_back_and_an_empty_one_clears_it() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.onboarding.mark_named(user, at(0)).await.unwrap();

    let answers = answers();
    for (done, answer) in answers.iter().enumerate() {
        let progress = stored
            .onboarding
            .save_step(user, answer.clone(), at(1))
            .await
            .unwrap();
        let step = answer.step().number();
        assert_eq!(progress, Progress::new(step, None).unwrap());
        let read = stored.onboarding.read(user).await.unwrap();
        assert_eq!(read, answered(step, &answers[..=done]), "step {step}");
    }

    let empty = [
        StepAnswer::Preferences(Preferences {
            display_currency: None,
            cryptos: None,
            stock_interest: None,
        }),
        StepAnswer::Institutions(None),
        StepAnswer::Income(None),
        StepAnswer::FixedExpenses(None),
        StepAnswer::BudgetPlan(None),
        StepAnswer::Goals(None),
    ];
    for answer in empty {
        stored
            .onboarding
            .save_step(user, answer, at(2))
            .await
            .unwrap();
    }
    assert_eq!(
        stored.onboarding.read(user).await.unwrap(),
        answered(7, &[])
    );
}

#[tokio::test]
async fn each_plan_is_stored_with_its_split_and_reads_back_as_saved() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.onboarding.mark_named(user, at(0)).await.unwrap();

    for plan in BudgetPlan::ALL.iter().copied() {
        let choice = match plan.split() {
            Some(_) => PlanChoice::new(plan, None, None, None),
            None => PlanChoice::new(plan, Some(60), Some(0), Some(40)),
        }
        .unwrap();
        stored
            .onboarding
            .save_step(user, StepAnswer::BudgetPlan(Some(choice)), at(1))
            .await
            .unwrap();

        let split: (i16, i16, i16) = sqlx::query_as(
            "SELECT spending_percent, saving_percent, investing_percent \
             FROM barras.financial_profiles WHERE user_id = $1",
        )
        .bind(user.as_uuid())
        .fetch_one(&mut stored.connect().await)
        .await
        .unwrap();
        let saved = choice.split();
        let expected = (
            i16::from(saved.spending),
            i16::from(saved.saving),
            i16::from(saved.investing),
        );
        assert_eq!(split, expected, "{}", plan.code());
        let read = stored.onboarding.read(user).await.unwrap();
        assert_eq!(read.budget_plan, Some(choice), "{}", plan.code());
    }
}

#[tokio::test]
async fn read_answers_a_person_with_no_row_with_settings_alone_and_with_both() {
    let stored = Stored::start().await;
    let nobody = stored.user(1).await;
    let named = stored.user(2).await;
    let both = stored.user(3).await;
    let profile_alone = stored.user(4).await;
    stored.onboarding.mark_named(named, at(0)).await.unwrap();
    stored.onboarding.mark_named(both, at(0)).await.unwrap();
    let [_, institutions, ..] = answers();
    stored
        .onboarding
        .save_step(both, institutions.clone(), at(1))
        .await
        .unwrap();
    // A profile without settings, which no write of the repository makes: it reads as answered
    // by a person who has not started.
    stored.profile(profile_alone).await;
    sqlx::query(
        "UPDATE barras.financial_profiles SET institutions = '{nequi,bbva}' WHERE user_id = $1",
    )
    .bind(profile_alone.as_uuid())
    .execute(&mut stored.connect().await)
    .await
    .unwrap();

    let read = |user| stored.onboarding.read(user);
    assert_eq!(read(nobody).await.unwrap(), Onboarding::new_person());
    assert_eq!(read(named).await.unwrap(), answered(1, &[]));
    assert_eq!(
        read(both).await.unwrap(),
        answered(3, std::slice::from_ref(&institutions))
    );
    assert_eq!(
        read(profile_alone).await.unwrap(),
        answered(0, &[institutions])
    );
}

#[tokio::test]
async fn a_lower_step_keeps_the_progress_at_its_highest() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.onboarding.mark_named(user, at(0)).await.unwrap();
    let [preferences, .., goals] = answers();

    stored
        .onboarding
        .save_step(user, goals, at(1))
        .await
        .unwrap();
    let progress = stored
        .onboarding
        .save_step(user, preferences.clone(), at(2))
        .await
        .unwrap();

    assert_eq!(progress, Progress::new(7, None).unwrap());
    let read = stored.onboarding.read(user).await.unwrap();
    assert_eq!(read.progress, progress);
    assert_eq!(read.preferences, answered(2, &[preferences]).preferences);
    // Every write moves the last change, even one that leaves the progress where it was.
    assert_eq!(stored.times(user).await, (at(0), at(2)));
    assert_eq!(stored.profile_times(user).await, (at(1), at(2)));
}

#[tokio::test]
async fn two_saves_at_once_of_different_steps_both_land_and_the_progress_is_the_higher() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.onboarding.mark_named(user, at(0)).await.unwrap();
    let [_, institutions, .., goals] = answers();

    // The test holds the person's row, so that both saves wait for it, each on a connection of
    // its own: the higher step first, then the lower, which a save that did not lock the progress
    // before reading it would read as 1 and write back over the higher. It lets go once both wait.
    let mut holder = stored.connect().await;
    let mut held = holder.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM barras.user_settings WHERE user_id = $1 FOR UPDATE")
        .bind(user.as_uuid())
        .execute(&mut *held)
        .await
        .unwrap();
    let higher = stored.onboarding.save_step(user, goals.clone(), at(1));
    let lower = async {
        stored.waiting_for_a_lock(1).await;
        stored
            .onboarding
            .save_step(user, institutions.clone(), at(1))
            .await
    };
    let release = async {
        stored.waiting_for_a_lock(2).await;
        held.commit().await.unwrap();
    };

    let (higher, lower, ()) = tokio::join!(higher, lower, release);

    let seven = Progress::new(7, None).unwrap();
    assert_eq!((higher.unwrap(), lower.unwrap()), (seven, seven));
    let read = stored.onboarding.read(user).await.unwrap();
    assert_eq!(read, answered(7, &[institutions, goals]));
}

#[tokio::test]
async fn two_saves_at_once_of_one_step_both_land_and_one_answer_is_kept_whole() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.onboarding.mark_named(user, at(0)).await.unwrap();
    let [_, _, first, ..] = answers();
    // Every field differs from the first's, so that a mix of the two would show.
    let second = StepAnswer::Income(Some(
        Income::new(Currency::USD, cents(150_000), Some(cents(210_000))).unwrap(),
    ));

    // The test holds the person's row, so that both saves wait for it, each on a connection of
    // its own, and are under way at once. It lets go once both wait.
    let mut holder = stored.connect().await;
    let mut held = holder.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM barras.user_settings WHERE user_id = $1 FOR UPDATE")
        .bind(user.as_uuid())
        .execute(&mut *held)
        .await
        .unwrap();
    let release = async {
        stored.waiting_for_a_lock(2).await;
        held.commit().await.unwrap();
    };

    let (one, other, ()) = tokio::join!(
        stored.onboarding.save_step(user, first.clone(), at(1)),
        stored.onboarding.save_step(user, second.clone(), at(1)),
        release,
    );

    let four = Progress::new(4, None).unwrap();
    assert_eq!((one.unwrap(), other.unwrap()), (four, four));
    let read = stored.onboarding.read(user).await.unwrap();
    // Either may take the lock first; the later's answer is the one kept.
    let kept = [answered(4, &[first]), answered(4, &[second])];
    assert!(kept.contains(&read), "the income is one answer whole");
}

#[tokio::test]
async fn naming_makes_the_row_at_the_time_given_and_moves_no_one_back() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    let first = stored.onboarding.mark_named(user, at(0)).await.unwrap();
    assert_eq!(first, Progress::new(1, None).unwrap());
    assert_eq!(stored.times(user).await, (at(0), at(0)));

    let [.., goals] = answers();
    stored
        .onboarding
        .save_step(user, goals, at(1))
        .await
        .unwrap();
    let again = stored.onboarding.mark_named(user, at(2)).await.unwrap();

    assert_eq!(again, Progress::new(7, None).unwrap());
    assert_eq!(stored.times(user).await, (at(0), at(2)));
}

#[tokio::test]
async fn completing_twice_keeps_the_first_time_and_moves_the_last_change() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.onboarding.mark_named(user, at(0)).await.unwrap();

    let first = stored.onboarding.complete(user, at(1)).await.unwrap();
    let second = stored.onboarding.complete(user, at(2)).await.unwrap();

    assert_eq!(first, Progress::new(1, Some(at(1))).unwrap());
    assert_eq!(second, first);
    assert_eq!(stored.onboarding.read(user).await.unwrap().progress, first);
    assert_eq!(stored.times(user).await, (at(0), at(2)));
}

#[tokio::test]
async fn a_step_or_a_finish_before_the_name_is_refused_and_writes_nothing() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    for answer in answers() {
        let error = stored
            .onboarding
            .save_step(user, answer, at(0))
            .await
            .unwrap_err();
        assert_eq!(error.code(), "ONBOARDING_NAME_REQUIRED");
    }
    let error = stored.onboarding.complete(user, at(0)).await.unwrap_err();
    assert_eq!(error.code(), "ONBOARDING_NAME_REQUIRED");

    assert_eq!(stored.rows(user).await, (0, 0));
}

/// Every code of `T`'s catalog, then one outside it.
fn catalog<T: FixedCode>() -> (Vec<&'static str>, &'static str) {
    (T::ALL.iter().map(|item| item.code()).collect(), "unknown")
}

#[tokio::test]
async fn every_code_of_each_catalog_passes_its_check_and_one_outside_is_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.profile(user).await;
    // Each list is written whole, and each code alone; a list's other columns are those its
    // step's CHECK requires.
    let lists = [
        (
            "UPDATE barras.financial_profiles SET cryptos = $1 WHERE user_id = $2",
            "financial_profiles_cryptos_check",
            catalog::<Crypto>(),
        ),
        (
            "UPDATE barras.financial_profiles SET institutions = $1 WHERE user_id = $2",
            "financial_profiles_institutions_check",
            catalog::<Institution>(),
        ),
        (
            "UPDATE barras.financial_profiles SET fixed_expense_kinds = $1, \
             fixed_expenses_currency = 'COP', fixed_expenses_total = 1 WHERE user_id = $2",
            "financial_profiles_fixed_expense_kinds_check",
            catalog::<ExpenseKind>(),
        ),
        (
            "UPDATE barras.financial_profiles SET goals = $1 WHERE user_id = $2",
            "financial_profiles_goals_check",
            catalog::<Goal>(),
        ),
    ];
    for (statement, check, (codes, outside)) in lists {
        let written = stored.write(statement, codes.clone(), user).await;
        stored.passed(written, user, &codes.join(",")).await;
        for code in codes {
            let written = stored.write(statement, vec![code], user).await;
            stored.passed(written, user, code).await;
        }
        assert_eq!(
            stored.write(statement, vec![outside], user).await,
            refused_by(check)
        );
    }

    let interest = "UPDATE barras.financial_profiles SET stock_interest = $1 WHERE user_id = $2";
    let (codes, outside) = catalog::<StockInterest>();
    for code in codes {
        let written = stored.write(interest, code, user).await;
        stored.passed(written, user, code).await;
    }
    assert_eq!(
        stored.write(interest, outside, user).await,
        refused_by("financial_profiles_stock_interest_check")
    );

    // Each plan with its split: a fixed plan's own, and a custom one's as a person might pick it.
    let plan = "UPDATE barras.financial_profiles SET budget_plan = $1[1], \
                spending_percent = $1[2]::smallint, saving_percent = $1[3]::smallint, \
                investing_percent = $1[4]::smallint WHERE user_id = $2";
    let with_split = |code: &str, split: Option<Split>| {
        let split = split.unwrap_or(Split {
            spending: 50,
            saving: 30,
            investing: 20,
        });
        let shares = [split.spending, split.saving, split.investing].map(|share| share.to_string());
        [vec![code.to_owned()], shares.to_vec()].concat()
    };
    for budget_plan in BudgetPlan::ALL.iter().copied() {
        let row = with_split(budget_plan.code(), budget_plan.split());
        let written = stored.write(plan, row, user).await;
        stored.passed(written, user, budget_plan.code()).await;
    }
    assert_eq!(
        stored.write(plan, with_split("unknown", None), user).await,
        refused_by("financial_profiles_budget_plan_check")
    );
}

#[tokio::test]
async fn a_code_list_with_a_repeat_a_null_or_another_shape_is_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.profile(user).await;
    // The value is the list as Postgres writes it, so that a shape no bound list takes can be
    // written: two dimensions, or a first index other than 1.
    let lists = [
        (
            "UPDATE barras.financial_profiles SET cryptos = $1::text::text[] WHERE user_id = $2",
            "financial_profiles_cryptos_check",
            catalog::<Crypto>().0,
        ),
        (
            "UPDATE barras.financial_profiles SET institutions = $1::text::text[] \
             WHERE user_id = $2",
            "financial_profiles_institutions_check",
            catalog::<Institution>().0,
        ),
        (
            "UPDATE barras.financial_profiles SET fixed_expense_kinds = $1::text::text[], \
             fixed_expenses_currency = 'COP', fixed_expenses_total = 1 WHERE user_id = $2",
            "financial_profiles_fixed_expense_kinds_check",
            catalog::<ExpenseKind>().0,
        ),
        (
            "UPDATE barras.financial_profiles SET goals = $1::text::text[] WHERE user_id = $2",
            "financial_profiles_goals_check",
            catalog::<Goal>().0,
        ),
    ];
    for (statement, check, codes) in lists {
        let (first, second) = (codes[0], codes[1]);
        let mut refused: Vec<String> = codes
            .iter()
            .map(|code| format!("{{{code},{code}}}"))
            .collect();
        refused.extend([
            format!("{{{first},{second},{first}}}"),
            "{NULL}".to_owned(),
            format!("{{{first},NULL}}"),
            format!("{{{{{first}}},{{{second}}}}}"),
            format!("{{{{{first},{second}}}}}"),
            format!("[2:3]={{{first},{second}}}"),
            format!("[0:0]={{{first}}}"),
        ]);
        for list in refused {
            assert_eq!(
                stored.write(statement, list.clone(), user).await,
                refused_by(check),
                "{list}"
            );
        }
        let passes = format!("{{{first},{second}}}");
        let written = stored.write(statement, passes.clone(), user).await;
        stored.passed(written, user, &passes).await;
    }

    // A person picks none of the cryptos, institutions or fixed expenses, and 1 to 4 goals.
    let statement = "UPDATE barras.financial_profiles SET cryptos = $1::text::text[], \
                     institutions = $1::text::text[] WHERE user_id = $2";
    let written = stored.write(statement, "{}", user).await;
    stored.passed(written, user, "{}").await;
    let goals = "UPDATE barras.financial_profiles SET goals = $1::text::text[] WHERE user_id = $2";
    let all = catalog::<Goal>().0.join(",");
    let written = stored.write(goals, format!("{{{all}}}"), user).await;
    stored.passed(written, user, &all).await;
    for list in ["{}".to_owned(), format!("{{{all},grow_money}}")] {
        assert_eq!(
            stored.write(goals, list.clone(), user).await,
            refused_by("financial_profiles_goals_check"),
            "{list}"
        );
    }
}

#[tokio::test]
async fn an_income_needs_its_currency_a_net_above_zero_and_a_gross_at_least_the_net() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.profile(user).await;

    let passes = [
        "UPDATE barras.financial_profiles \
         SET income_currency = 'COP', net_income = 0.01, gross_income = NULL WHERE user_id = $1",
        "UPDATE barras.financial_profiles \
         SET income_currency = 'USD', net_income = 5, gross_income = 5 WHERE user_id = $1",
        "UPDATE barras.financial_profiles \
         SET income_currency = 'EUR', net_income = 5, gross_income = 5.01 WHERE user_id = $1",
        "UPDATE barras.financial_profiles \
         SET income_currency = NULL, net_income = NULL, gross_income = NULL WHERE user_id = $1",
    ];
    for statement in passes {
        let written = stored.run(statement, user).await;
        stored.passed(written, user, statement).await;
    }

    let refused = [
        // A net without its currency, and a currency without its net.
        "UPDATE barras.financial_profiles \
         SET income_currency = NULL, net_income = 5, gross_income = NULL WHERE user_id = $1",
        "UPDATE barras.financial_profiles \
         SET income_currency = 'COP', net_income = NULL, gross_income = NULL WHERE user_id = $1",
        // A gross alone.
        "UPDATE barras.financial_profiles \
         SET income_currency = NULL, net_income = NULL, gross_income = 5 WHERE user_id = $1",
        "UPDATE barras.financial_profiles \
         SET income_currency = 'COP', net_income = NULL, gross_income = 5 WHERE user_id = $1",
        // A net at or below zero.
        "UPDATE barras.financial_profiles \
         SET income_currency = 'COP', net_income = 0, gross_income = NULL WHERE user_id = $1",
        "UPDATE barras.financial_profiles \
         SET income_currency = 'COP', net_income = -5, gross_income = NULL WHERE user_id = $1",
        // A gross below the net.
        "UPDATE barras.financial_profiles \
         SET income_currency = 'COP', net_income = 5, gross_income = 4.99 WHERE user_id = $1",
    ];
    for statement in refused {
        assert_eq!(
            stored.run(statement, user).await,
            refused_by("financial_profiles_income_check"),
            "{statement}"
        );
    }

    let off_the_list = "UPDATE barras.financial_profiles \
                        SET income_currency = 'GBP', net_income = 5 WHERE user_id = $1";
    assert_eq!(
        stored.run(off_the_list, user).await,
        Some((
            "23503".to_owned(),
            "financial_profiles_income_currency_fkey".to_owned()
        ))
    );
}

#[tokio::test]
async fn fixed_expenses_need_their_kinds_their_currency_and_a_total_above_zero() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.profile(user).await;

    let passes = [
        "UPDATE barras.financial_profiles SET fixed_expense_kinds = '{}', \
         fixed_expenses_currency = 'COP', fixed_expenses_total = 0.01 WHERE user_id = $1",
        "UPDATE barras.financial_profiles SET fixed_expense_kinds = NULL, \
         fixed_expenses_currency = NULL, fixed_expenses_total = NULL WHERE user_id = $1",
    ];
    for statement in passes {
        let written = stored.run(statement, user).await;
        stored.passed(written, user, statement).await;
    }

    let refused = [
        // One of the three missing.
        "UPDATE barras.financial_profiles SET fixed_expense_kinds = NULL, \
         fixed_expenses_currency = 'COP', fixed_expenses_total = 5 WHERE user_id = $1",
        "UPDATE barras.financial_profiles SET fixed_expense_kinds = '{housing}', \
         fixed_expenses_currency = NULL, fixed_expenses_total = 5 WHERE user_id = $1",
        "UPDATE barras.financial_profiles SET fixed_expense_kinds = '{housing}', \
         fixed_expenses_currency = 'COP', fixed_expenses_total = NULL WHERE user_id = $1",
        // A total at or below zero.
        "UPDATE barras.financial_profiles SET fixed_expense_kinds = '{housing}', \
         fixed_expenses_currency = 'COP', fixed_expenses_total = 0 WHERE user_id = $1",
        "UPDATE barras.financial_profiles SET fixed_expense_kinds = '{housing}', \
         fixed_expenses_currency = 'COP', fixed_expenses_total = -1 WHERE user_id = $1",
    ];
    for statement in refused {
        assert_eq!(
            stored.run(statement, user).await,
            refused_by("financial_profiles_fixed_expenses_check"),
            "{statement}"
        );
    }

    let off_the_list = "UPDATE barras.financial_profiles SET fixed_expense_kinds = '{}', \
                        fixed_expenses_currency = 'GBP', fixed_expenses_total = 5 \
                        WHERE user_id = $1";
    assert_eq!(
        stored.run(off_the_list, user).await,
        Some((
            "23503".to_owned(),
            "financial_profiles_fixed_expenses_currency_fkey".to_owned()
        ))
    );
}

#[tokio::test]
async fn a_plan_needs_its_split_in_steps_of_5_from_0_to_60_summing_to_100() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.profile(user).await;
    let statement = "UPDATE barras.financial_profiles SET budget_plan = 'custom', \
                     spending_percent = $1[1], saving_percent = $1[2], investing_percent = $1[3] \
                     WHERE user_id = $2";

    for split in [
        [60, 40, 0],
        [0, 60, 40],
        [40, 0, 60],
        [35, 35, 30],
        [60, 25, 15],
    ] {
        let written = stored.write(statement, split.to_vec(), user).await;
        stored.passed(written, user, &format!("{split:?}")).await;
    }
    let refused: [[Option<i16>; 3]; 9] = [
        // A share missing.
        [None, Some(50), Some(50)],
        [Some(50), None, Some(50)],
        [Some(50), Some(50), None],
        // A sum off by 5.
        [Some(55), Some(30), Some(10)],
        [Some(60), Some(30), Some(15)],
        // Not in steps of 5.
        [Some(42), Some(33), Some(25)],
        // Over 60, and below 0.
        [Some(65), Some(25), Some(10)],
        [Some(-5), Some(60), Some(45)],
        [Some(i16::MAX), Some(i16::MAX), Some(i16::MAX)],
    ];
    for split in refused {
        assert_eq!(
            stored.write(statement, split.to_vec(), user).await,
            refused_by("financial_profiles_split_check"),
            "{split:?}"
        );
    }

    let mismatched = [
        // A plan without its split, and a split without its plan.
        "UPDATE barras.financial_profiles SET budget_plan = 'balanced', spending_percent = NULL, \
         saving_percent = NULL, investing_percent = NULL WHERE user_id = $1",
        "UPDATE barras.financial_profiles SET budget_plan = NULL, spending_percent = 60, \
         saving_percent = 25, investing_percent = 15 WHERE user_id = $1",
    ];
    for statement in mismatched {
        assert_eq!(
            stored.run(statement, user).await,
            refused_by("financial_profiles_split_check"),
            "{statement}"
        );
    }
}

#[tokio::test]
async fn a_fixed_plan_stored_with_a_split_other_than_its_own_of_today_reads_back_as_stored() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.onboarding.mark_named(user, at(0)).await.unwrap();
    stored.profile(user).await;
    let statement = "UPDATE barras.financial_profiles SET budget_plan = $1[1], \
                     spending_percent = $1[2]::smallint, saving_percent = $1[3]::smallint, \
                     investing_percent = $1[4]::smallint WHERE user_id = $2";

    // As rows saved before each plan's split changed hold them: another plan's split, or one
    // that no plan has.
    for (plan, spending, saving, investing) in [
        (BudgetPlan::Saver, 60, 25, 15),
        (BudgetPlan::Balanced, 55, 15, 30),
        (BudgetPlan::Investor, 50, 20, 30),
    ] {
        let shares = [spending, saving, investing].map(|share: u8| share.to_string());
        let row = [vec![plan.code().to_owned()], shares.to_vec()].concat();
        assert_eq!(stored.write(statement, row, user).await, None);

        let read = stored.onboarding.read(user).await.unwrap().budget_plan;
        let split = Split {
            spending,
            saving,
            investing,
        };
        let read = read.map(|choice| (choice.plan(), choice.split()));
        assert_eq!(read, Some((plan, split)), "{}", plan.code());
    }
}

#[tokio::test]
async fn deleting_the_account_deletes_its_profile() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.onboarding.mark_named(user, at(0)).await.unwrap();
    for answer in answers() {
        stored
            .onboarding
            .save_step(user, answer, at(1))
            .await
            .unwrap();
    }

    sqlx::query("DELETE FROM barras.users WHERE id = $1")
        .bind(user.as_uuid())
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    assert_eq!(stored.rows(user).await, (0, 0));
}

#[tokio::test]
async fn a_profile_its_types_refuse_answers_an_outage_that_names_its_table() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.onboarding.mark_named(user, at(0)).await.unwrap();
    stored.list_a_code_no_currency_has().await;
    stored.profile(user).await;
    sqlx::query(
        "UPDATE barras.financial_profiles SET income_currency = 'gbp', net_income = 5 \
         WHERE user_id = $1",
    )
    .bind(user.as_uuid())
    .execute(&mut stored.connect().await)
    .await
    .unwrap();

    let error = stored.onboarding.read(user).await.unwrap_err();

    assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
    let cause = std::error::Error::source(&error).map(ToString::to_string);
    assert_eq!(
        cause.as_deref(),
        Some("a row of barras.financial_profiles cannot be read")
    );
}
