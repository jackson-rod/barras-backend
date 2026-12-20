//! A write dropped while it waits for Postgres, as a request's is when its app closes the
//! connection or its time runs out, against a real one: whatever wait it is dropped at, the
//! connection it held goes back to the pool outside any transaction, so the next write that is
//! answered as saved is saved. The driver sees to it, so this guards each change of its version:
//! sqlx 0.9.0 lost that write.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{
    DatabaseUrl, OnboardingRepository, Pools, SettingsRepository, migrate,
};
use barras_kernel::{Currency, UserId};
use barras_settings::ports::{OnboardingStore, SettingsStore};
use barras_testkit::{PostgresContainer, dropped_at_wait};
use sqlx::{Connection, PgConnection};
use time::OffsetDateTime;
use uuid::Uuid;

/// An account with nothing else, the `n`-th.
async fn user(connection: &mut PgConnection, n: usize) -> UserId {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO barras.users (id, email, role, created_at) VALUES ($1, $2, 'trader', now())",
    )
    .bind(id)
    .bind(format!("person{n}@example.com"))
    .execute(connection)
    .await
    .unwrap();
    UserId::from_uuid(id)
}

/// The currency the person's row holds, as `connection` sees it; `None` without a row.
async fn saved_currency(connection: &mut PgConnection, user: UserId) -> Option<String> {
    sqlx::query_scalar("SELECT display_currency FROM barras.user_settings WHERE user_id = $1")
        .bind(user.as_uuid())
        .fetch_optional(connection)
        .await
        .unwrap()
        .flatten()
}

/// The write dropped opens a transaction; the one after it is a statement alone, which a
/// transaction left open would take in and never commit. A person and a pool of their own for each
/// wait, so that nothing a drop leaves behind reaches the next.
#[tokio::test]
async fn a_write_dropped_wherever_it_waits_never_takes_the_next_one_with_it() {
    let container = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(container.url()).unwrap();
    migrate(&url).await.unwrap();
    let mut outside = PgConnection::connect(container.url()).await.unwrap();
    // Through the relay, so that no answer is there before the write waits for it.
    let url = DatabaseUrl::parse(&container.same_thread_url().await).unwrap();
    let now = OffsetDateTime::now_utc();

    let mut waits = 0;
    loop {
        waits += 1;
        let person = user(&mut outside, waits).await;
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(1).unwrap());
        let settings = SettingsRepository::new(&pools);
        let onboarding = OnboardingRepository::new(&pools);
        // Opens the pool's one connection, so that the waits counted are the write's own.
        settings.read(person).await.unwrap();

        let finished = dropped_at_wait(waits, onboarding.mark_named(person, now)).await;
        settings
            .set_display_currency(person, Some(Currency::USD), now)
            .await
            .unwrap_or_else(|error| panic!("dropped at wait {waits}: {error:?}"));

        let saved = saved_currency(&mut outside, person).await;
        assert_eq!(saved.as_deref(), Some("USD"), "dropped at wait {waits}");
        if finished {
            break;
        }
    }
    // Nine round trips, each with a wait at least: the pool's check of the connection, the
    // `BEGIN`, two for each of the three statements, prepared and then run, and the `COMMIT`.
    assert!(waits > 9, "the write finished at wait {waits}");
}
