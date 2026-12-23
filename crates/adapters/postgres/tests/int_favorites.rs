//! Each person's favourites in Postgres, against a real one in a container of each test's own, on
//! the catalog the migrations list: the newest star first, with its quote and its sparkline; a star
//! that changes nothing the second time; the limit, which two stars at once never pass; a delisted
//! favourite, which stays; the person's deletion, which takes theirs alone; the pool of every
//! method; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{DatabaseUrl, MarketsFavoriteRepository, Pools, migrate};
use barras_kernel::{AppError, InstrumentId, UserId};
use barras_markets::ports::FavoriteStore;
use barras_testkit::{PostgresContainer, closed_port};
use sqlx::{Connection, PgConnection};
use time::macros::datetime;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const NOW: OffsetDateTime = datetime!(2026-12-22 15:07 UTC);

/// Bitcoin, which onboarding names, and Global Dollar, by the ids their migration gives them.
const BITCOIN: InstrumentId = instrument(0x1);
const GLOBAL_DOLLAR: InstrumentId = instrument(0x7);

const fn instrument(n: u128) -> InstrumentId {
    InstrumentId::from_uuid(Uuid::from_u128(
        0x01a2_95e5_e000_7000_8000_0000_000a_0000 + n,
    ))
}

struct Stored {
    container: PostgresContainer,
    favorites: MarketsFavoriteRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        // The read pool reaches nothing, so every test shows that the favourites take the primary.
        Self {
            favorites: MarketsFavoriteRepository::new(&pools(&url, &out_of_reach())),
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    fn user(&self, n: u128) -> UserId {
        let id = Uuid::from_u128(0x0190_0000_0000_7000_8000_0000_0000_0000 + n);
        self.container.psql(&format!(
            "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ('{id}', 'person{n}@example.com', 'trader', now())"
        ));
        UserId::from_uuid(id)
    }

    /// Stars `count` listed instruments but Bitcoin and Global Dollar, by one statement that skips
    /// the repository.
    fn stars_of(&self, user: UserId, count: u32) {
        self.container.psql(&format!(
            "INSERT INTO barras.favorites (user_id, instrument_id, created_at) \
             SELECT '{user}', id, now() FROM barras.instruments \
             WHERE id NOT IN ('{BITCOIN}', '{GLOBAL_DOLLAR}') ORDER BY id LIMIT {count}"
        ));
    }

    fn count(&self, user: UserId) -> String {
        self.container.psql(&format!(
            "SELECT count(*) FROM barras.favorites WHERE user_id = '{user}'"
        ))
    }

    fn delist(&self, id: InstrumentId) {
        self.container.psql(&format!(
            "UPDATE barras.instruments SET delisted_at = listed_at + interval '1 day' \
             WHERE id = '{id}'"
        ));
    }

    async fn listed(&self, user: UserId) -> Vec<InstrumentId> {
        let listings = self.favorites.list(user).await.unwrap();
        listings.iter().map(|listing| listing.id()).collect()
    }

    /// Returns once `sessions` sessions of the database wait for a lock.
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
}

fn pools(primary: &DatabaseUrl, read: &DatabaseUrl) -> Pools {
    Pools::new("barras-api", primary, read, NonZeroU32::new(4).unwrap())
}

/// A URL at which no database answers.
fn out_of_reach() -> DatabaseUrl {
    let port = closed_port();
    DatabaseUrl::parse(&format!("postgres://barras:secret@127.0.0.1:{port}/barras")).unwrap()
}

#[tokio::test]
async fn the_newest_star_comes_first_and_a_star_again_keeps_its_time() {
    let stored = Stored::start().await;
    let (user, other) = (stored.user(1), stored.user(2));
    let store = &stored.favorites;
    let ether = instrument(0x3);
    let at = |minutes| NOW + Duration::minutes(minutes);

    // Neither the order of the ids nor that of the names is the order of the stars.
    store.star(user, GLOBAL_DOLLAR, at(1)).await.unwrap();
    store.star(user, BITCOIN, at(3)).await.unwrap();
    store.star(user, ether, at(2)).await.unwrap();
    store.star(other, ether, at(9)).await.unwrap();
    let expected = [BITCOIN, ether, GLOBAL_DOLLAR];
    assert_eq!(stored.listed(user).await, expected);

    store.star(user, GLOBAL_DOLLAR, at(5)).await.unwrap();
    assert_eq!(stored.listed(user).await, expected);
    assert_eq!(stored.listed(other).await, [ether]);
}

#[tokio::test]
async fn a_favourite_has_its_quote_and_the_closes_of_its_last_24_hours() {
    let stored = Stored::start().await;
    let user = stored.user(1);
    stored.container.psql(&format!(
        "INSERT INTO barras.quotes_latest \
             VALUES ('{BITCOIN}', 88250.5, -1.25, 89900, 87010.25, 1204.55, 106301244.12, now()); \
         INSERT INTO barras.market_bars \
             SELECT '{BITCOIN}', '1h', date_trunc('hour', now()) - (26 - n) * interval '1 hour', \
                    n, n, n, n, 1 \
             FROM generate_series(1, 26) AS n; \
         INSERT INTO barras.market_bars \
             VALUES ('{BITCOIN}', '1m', date_trunc('minute', now()), 77, 77, 77, 77, 1)"
    ));
    for id in [BITCOIN, GLOBAL_DOLLAR] {
        stored.favorites.star(user, id, NOW).await.unwrap();
    }

    let [bitcoin, dollar] = stored
        .favorites
        .list(user)
        .await
        .unwrap()
        .try_into()
        .unwrap();

    let price = bitcoin.market.quote.map(|quote| quote.price.decimal());
    assert_eq!(price.unwrap().to_string(), "88250.5");
    let code = bitcoin.market.instrument.onboarding_code;
    assert_eq!(code.unwrap().as_str(), "btc");
    let closes = bitcoin.sparkline.iter();
    let closes: Vec<_> = closes.map(|close| close.decimal().to_string()).collect();
    let expected: Vec<_> = (3..=26).map(|close| close.to_string()).collect();
    assert_eq!(closes, expected);
    assert_eq!((dollar.market.quote, dollar.sparkline), (None, vec![]));
}

#[tokio::test]
async fn a_star_and_its_removal_are_each_the_persons_and_done_twice_change_nothing() {
    let stored = Stored::start().await;
    let (user, other) = (stored.user(1), stored.user(2));
    let store = &stored.favorites;
    store.star(other, BITCOIN, NOW).await.unwrap();
    assert!(!store.is_starred(user, BITCOIN).await.unwrap());

    for _ in 0..2 {
        store.star(user, BITCOIN, NOW).await.unwrap();
        assert!(store.is_starred(user, BITCOIN).await.unwrap());
    }
    assert!(!store.is_starred(user, GLOBAL_DOLLAR).await.unwrap());
    assert_eq!(stored.count(user), "1");

    for _ in 0..2 {
        store.unstar(user, BITCOIN).await.unwrap();
        assert!(!store.is_starred(user, BITCOIN).await.unwrap());
    }
    assert!(store.is_starred(other, BITCOIN).await.unwrap());
}

#[tokio::test]
async fn a_delisted_favourite_stays_until_its_star_is_removed_and_takes_no_new_one() {
    let stored = Stored::start().await;
    let (user, late) = (stored.user(1), stored.user(2));
    let store = &stored.favorites;
    store.star(user, BITCOIN, NOW).await.unwrap();
    stored.delist(BITCOIN);

    let listings = store.list(user).await.unwrap();
    assert!(listings[0].market.delisted_at.is_some());
    store.star(user, BITCOIN, NOW).await.unwrap();
    for id in [BITCOIN, InstrumentId::generate()] {
        let refused = store.star(late, id, NOW).await;
        assert_eq!(refused.unwrap_err().code(), "INSTRUMENT_NOT_FOUND");
    }
    store.unstar(user, BITCOIN).await.unwrap();
    let again = store.star(user, BITCOIN, NOW).await;
    assert_eq!(again.unwrap_err().code(), "INSTRUMENT_NOT_FOUND");
}

#[tokio::test]
async fn a_person_at_the_limit_keeps_a_star_they_have_and_a_removal_makes_room() {
    let stored = Stored::start().await;
    let user = stored.user(1);
    let store = &stored.favorites;
    stored.stars_of(user, 49);
    store.star(user, BITCOIN, NOW).await.unwrap();

    let refused = store.star(user, GLOBAL_DOLLAR, NOW).await;
    assert_eq!(refused.unwrap_err().code(), "FAVORITE_LIMIT_REACHED");
    store.star(user, BITCOIN, NOW).await.unwrap();
    assert_eq!(stored.listed(user).await.len(), 50);

    store.unstar(user, BITCOIN).await.unwrap();
    store.star(user, GLOBAL_DOLLAR, NOW).await.unwrap();
    assert_eq!(stored.count(user), "50");
}

/// The two meet at the person's lock under `FAVS`, which a star must take before it counts; the
/// locks of capital's creates, under `ACCT` and `INVS`, are none of theirs.
#[tokio::test]
async fn two_stars_at_once_at_49_leave_the_person_with_50() {
    let stored = Stored::start().await;
    let (user, other) = (stored.user(1), stored.user(2));
    let store = &stored.favorites;
    stored.stars_of(user, 49);
    let mut holder = stored.connect().await;
    let mut capitals = stored.connect().await;
    for (connection, namespaces) in [
        (&mut holder, vec!["46415653"]),
        (&mut capitals, vec!["41434354", "494E5653"]),
    ] {
        sqlx::raw_sql("BEGIN")
            .execute(&mut *connection)
            .await
            .unwrap();
        for namespace in namespaces {
            sqlx::query(
                "SELECT pg_advisory_xact_lock(('x' || $1)::bit(32)::int, \
                     ('x' || right($2::uuid::text, 8))::bit(32)::int)",
            )
            .bind(namespace)
            .bind(user.as_uuid())
            .execute(&mut *connection)
            .await
            .unwrap();
        }
    }

    // Another person's star does not wait for this one's.
    store.star(other, BITCOIN, NOW).await.unwrap();
    let (one, two, ()) = tokio::join!(
        store.star(user, BITCOIN, NOW),
        store.star(user, GLOBAL_DOLLAR, NOW),
        async {
            stored.waiting_for_a_lock(2).await;
            sqlx::raw_sql("COMMIT").execute(&mut holder).await.unwrap();
        },
    );

    let (starred, refused): (Vec<_>, Vec<_>) = [one, two].into_iter().partition(Result::is_ok);
    assert_eq!((starred.len(), refused.len()), (1, 1));
    let refusal = refused[0].as_ref().unwrap_err().code();
    assert_eq!(refusal, "FAVORITE_LIMIT_REACHED");
    assert_eq!(stored.count(user), "50");
    drop(capitals);
}

// As capital's creates answer a person the purge deleted since their token was signed.
#[tokio::test]
async fn deleting_a_person_deletes_their_favourites_alone_and_they_star_nothing_more() {
    let stored = Stored::start().await;
    let (user, other) = (stored.user(1), stored.user(2));
    let store = &stored.favorites;
    for person in [user, other] {
        store.star(person, BITCOIN, NOW).await.unwrap();
    }

    stored
        .container
        .psql(&format!("DELETE FROM barras.users WHERE id = '{user}'"));

    assert_eq!(stored.count(user), "0");
    assert_eq!(stored.listed(other).await, [BITCOIN]);
    let gone = store.star(user, BITCOIN, NOW).await;
    assert_eq!(gone.unwrap_err().code(), "MARKETS_UNAVAILABLE");
}

#[tokio::test]
async fn every_method_answers_unavailable_when_the_primary_is_out_of_reach() {
    let store = MarketsFavoriteRepository::new(&pools(&out_of_reach(), &out_of_reach()));
    let user = UserId::generate();

    let (listed, starred, star, unstar) = tokio::join!(
        store.list(user),
        store.is_starred(user, BITCOIN),
        store.star(user, BITCOIN, NOW),
        store.unstar(user, BITCOIN),
    );

    for error in [
        listed.unwrap_err(),
        starred.unwrap_err(),
        star.unwrap_err(),
        unstar.unwrap_err(),
    ] {
        assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
    }
}
