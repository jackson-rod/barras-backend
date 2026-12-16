//! What settings keeps in Postgres, against a real one in a container of each test's own: the
//! currencies, equal to the list in code; a person's settings, read before any write, written one
//! setting at a time at the times given, and the tours they have seen, each held once; the CHECKs,
//! equal to the catalogs in code; the row gone with its account; and every failure the one code of
//! an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{DatabaseUrl, Pools, SettingsRepository, migrate};
use barras_kernel::{AppError, Currency, UserId};
use barras_settings::domain::currencies::CURRENCIES;
use barras_settings::domain::fixed_code::FixedCode;
use barras_settings::domain::language::Language;
use barras_settings::domain::settings::Settings;
use barras_settings::domain::tour::Tour;
use barras_settings::ports::SettingsStore;
use barras_testkit::{PostgresContainer, closed_port};
use sqlx::{Connection, PgConnection};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

struct Stored {
    container: PostgresContainer,
    settings: SettingsRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
        Self {
            settings: SettingsRepository::new(&pools),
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

    /// When the person's row was made and last changed.
    async fn times(&self, user: UserId) -> (OffsetDateTime, OffsetDateTime) {
        sqlx::query_as("SELECT created_at, updated_at FROM barras.user_settings WHERE user_id = $1")
            .bind(user.as_uuid())
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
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
        let refused = written.err()?;
        let refusal = refused.as_database_error().unwrap();
        Some((
            refusal.code().unwrap().into_owned(),
            refusal.constraint().unwrap().to_owned(),
        ))
    }
}

/// A time `minutes` after a fixed one, in whole seconds, which Postgres keeps exactly.
fn at(minutes: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap() + Duration::minutes(minutes)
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

    let with_both = stored
        .settings
        .set_display_currency(user, Some(Currency::EUR), at(0))
        .await
        .unwrap();
    let expected = Settings {
        display_currency: Some(Currency::EUR),
        language: Some(Language::En),
        tours_seen: vec![Tour::News],
        ..Settings::new_person()
    };
    assert_eq!(with_both, expected);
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
            tours_seen: vec![Tour::News],
            ..Settings::new_person()
        }
    );
    assert_eq!(stored.settings.read(user).await.unwrap(), without_currency);
}

#[tokio::test]
async fn a_person_s_first_write_makes_their_row_with_nothing_else_set() {
    let stored = Stored::start().await;
    let (by_currency, by_tour) = (stored.user(1).await, stored.user(2).await);

    let currency = stored
        .settings
        .set_display_currency(by_currency, Some(Currency::COP), at(0))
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
    let (by_currency, by_language, by_tour) = (
        stored.user(1).await,
        stored.user(2).await,
        stored.user(3).await,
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
    assert_eq!(stored.times(by_currency).await, (at(0), at(0)));
    assert_eq!(stored.times(by_language).await, (at(1), at(1)));
    assert_eq!(stored.times(by_tour).await, (at(2), at(2)));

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
    assert_eq!(stored.times(by_currency).await, (at(0), at(10)));
    assert_eq!(stored.times(by_language).await, (at(1), at(11)));
    assert_eq!(stored.times(by_tour).await, (at(2), at(12)));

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

    sqlx::query("DELETE FROM barras.users WHERE id = $1")
        .bind(user.as_uuid())
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM barras.user_settings")
        .fetch_one(&mut stored.connect().await)
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn a_row_its_types_refuse_answers_an_outage() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.row(user).await;
    // A currency the table lists and the code does not, as a migration ahead of its code would.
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

    let read = stored.settings.read(user).await.unwrap_err();
    let language = stored
        .settings
        .set_language(user, Some(Language::Es), at(0))
        .await
        .unwrap_err();

    for error in [read, language] {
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
    let user = UserId::from_uuid(Uuid::from_u128(1));

    let (read, currency, language, tour) = tokio::join!(
        settings.read(user),
        settings.set_display_currency(user, Some(Currency::USD), at(0)),
        settings.set_language(user, Some(Language::En), at(0)),
        settings.mark_tour_seen(user, Tour::Home, at(0)),
    );

    let codes = [
        read.unwrap_err().code(),
        currency.unwrap_err().code(),
        language.unwrap_err().code(),
        tour.unwrap_err().code(),
    ];
    assert_eq!(codes, ["SETTINGS_UNAVAILABLE"; 4]);
}
