//! Each person's price alerts in Postgres, against a real one in a container of each test's own, on
//! the catalog the migrations list: an alert made once under its id, listed the newest first; one
//! turned on again, whose minutes count from then; the limits, which two writes at once never pass;
//! the deletions, of an alert and of its person; what the table refuses; and every failure the one
//! code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod ledger;

use std::num::NonZeroU32;

use barras_adapter_postgres::{MarketsInstrumentRepository, MarketsPriceAlertRepository, Pools};
use barras_kernel::claim::DELETED_LIMIT;
use barras_kernel::{AppError, InstrumentId, UserId};
use barras_markets::domain::claim::{Attempt, Made};
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::instrument::Instrument;
use barras_markets::domain::market_number::MarketPrice;
use barras_markets::domain::price_alert::{
    AlertDirection, AlertLevel, NewPriceAlert, PriceAlert, PriceAlertId, PriceAsked,
};
use barras_markets::ports::{InstrumentStore, PriceAlertStore};
use ledger::{Held, Ledger, at, out_of_reach};
use uuid::Uuid;

/// Bitcoin, by the id its migration gives it.
const BITCOIN: InstrumentId =
    InstrumentId::from_uuid(Uuid::from_u128(0x01a2_95e5_e000_7000_8000_0000_000a_0001));

fn level(price: &str, direction: AlertDirection) -> AlertLevel {
    AlertLevel {
        price: MarketPrice::parse(price).unwrap(),
        direction,
    }
}

fn code<T>(answer: Result<T, MarketsError>) -> Option<&'static str> {
    answer.err().map(|error| error.code())
}

struct Stored {
    ledger: Ledger,
    store: MarketsPriceAlertRepository,
    bitcoin: Instrument,
}

impl Stored {
    async fn start() -> Self {
        let ledger = Ledger::start().await;
        let catalog = MarketsInstrumentRepository::new(&ledger.pools);
        Self {
            store: MarketsPriceAlertRepository::new(&ledger.primary_alone()),
            bitcoin: catalog.listed(BITCOIN).await.unwrap().unwrap(),
            ledger,
        }
    }

    /// A try at an alert of Bitcoin that rises to `price`.
    fn attempt(&self, id: PriceAlertId, price: &str) -> Attempt<PriceAlertId, NewPriceAlert> {
        let level = level(price, AlertDirection::Above);
        let asked = PriceAsked {
            instrument: BITCOIN,
            price: level.price,
        };
        Attempt {
            id,
            sent: asked.content(),
            judged: Ok(NewPriceAlert {
                instrument: self.bitcoin.clone(),
                level,
            }),
        }
    }

    /// An alert the person made `minutes` past the tests' time.
    async fn made(&self, user: UserId, minutes: i64) -> PriceAlert {
        let attempt = self.attempt(PriceAlertId::generate(), "90000.5");
        let made = self.store.create(user, attempt, at(minutes)).await;
        made.unwrap().into_record()
    }

    /// Gives the person `count` alerts that wait, or that fired, by one statement that skips the
    /// repository.
    fn give(&self, user: UserId, count: usize, fired_at: &str) {
        self.ledger.script(&format!(
            "INSERT INTO barras.price_alerts (id, user_id, instrument_id, price, direction, state, \
                 turned_on_at, fired_at, created_at, updated_at) \
             SELECT gen_random_uuid(), '{user}', '{BITCOIN}', 1, 'below', \
                 CASE WHEN {fired_at}::timestamptz IS NULL THEN 'waiting' ELSE 'fired' END, \
                 now(), {fired_at}, now(), now() FROM generate_series(1, {count});"
        ));
    }

    /// Marks the alert as fired `minutes` past the tests' time, as the job does.
    fn fire(&self, id: PriceAlertId, minutes: i64) {
        self.ledger.script(&format!(
            "UPDATE barras.price_alerts SET state = 'fired', fired_at = '{}' WHERE id = '{id}';",
            at(minutes)
        ));
    }

    /// What the job asks of the alert: its state and whether it was turned on `minutes` past the
    /// tests' time.
    fn waits_since(&self, id: PriceAlertId, minutes: i64) -> String {
        let read = format!(
            "SELECT state, turned_on_at = '{}' FROM barras.price_alerts WHERE id = '{id}';",
            at(minutes)
        );
        self.ledger.script(&read).trim().to_owned()
    }

    fn count(&self, table: &str) -> String {
        let count = format!("SELECT count(*) FROM barras.{table}");
        self.ledger.script(&count).trim().to_owned()
    }
}

#[tokio::test]
async fn the_newest_alert_comes_first_with_its_instrument_its_price_and_when_it_fired() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let second = stored.made(user, 2).await;
    let first = stored.made(user, 1).await;
    stored.made(other, 3).await;
    stored.fire(first.id, 5);

    let listed = stored.store.list(user).await.unwrap();

    let fired = PriceAlert {
        fired_at: Some(at(5)),
        ..first
    };
    assert_eq!(listed, [second.clone(), fired.clone()]);
    assert_eq!(second.instrument, stored.bitcoin);
    assert_eq!(second.level, level("90000.5", AlertDirection::Above));
    assert_eq!(stored.store.find(user, fired.id).await.unwrap(), fired);
    for (user, id) in [(other, fired.id), (user, PriceAlertId::generate())] {
        let none = stored.store.find(user, id).await;
        assert_eq!(code(none), Some("ALERT_NOT_FOUND"));
    }
}

#[tokio::test]
async fn an_alert_is_made_once_and_a_repeat_answers_it_as_it_is_now() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let id = PriceAlertId::generate();
    let refused = |error| Attempt {
        judged: Err(error),
        ..stored.attempt(id, "90000")
    };
    // What was refused claimed nothing.
    let reached = refused(MarketsError::AlertAlreadyReached);
    let first = stored.store.create(user, reached, at(0)).await;
    assert_eq!(code(first), Some("ALERT_ALREADY_REACHED"));
    assert_eq!(stored.count("record_claims"), "0");

    let made = stored
        .store
        .create(user, stored.attempt(id, "90000"), at(0));
    assert!(matches!(made.await.unwrap(), Made::First(_)));
    assert_eq!(stored.waits_since(id, 0), "waiting|t");
    stored.fire(id, 1);
    let late = refused(MarketsError::RecordIdNotValid);
    let repeat = stored.store.create(user, late, at(2)).await.unwrap();
    assert!(matches!(&repeat, Made::Repeat(alert) if alert.fired_at == Some(at(1))));
    assert_eq!(stored.waits_since(id, 0), "fired|t");

    for (user, price) in [(user, "90001"), (other, "90000")] {
        let taken = stored.store.create(user, stored.attempt(id, price), at(3));
        assert_eq!(code(taken.await), Some("RECORD_ID_TAKEN"));
    }
    stored.store.delete(user, id, at(4)).await.unwrap();
    let deleted = stored
        .store
        .create(user, stored.attempt(id, "90000"), at(5));
    assert_eq!(code(deleted.await), Some("RECORD_DELETED"));
}

#[tokio::test]
async fn an_alert_turned_on_again_waits_from_then_at_its_new_price() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let kept = stored.made(user, 0).await;
    let made = stored.made(user, 1).await;
    let below = level("80000", AlertDirection::Below);
    stored.fire(made.id, 2);

    let on = stored.store.turn_on(user, made.id, below, at(3)).await;

    let on = on.unwrap();
    assert_eq!((on.id, on.level, on.fired_at), (made.id, below, None));
    assert_eq!(stored.waits_since(made.id, 3), "waiting|t");
    // One that waits starts over too, so that no older minute fires it at its new price.
    let again = stored.store.turn_on(user, made.id, below, at(4)).await;
    assert_eq!(again.unwrap(), on);
    assert_eq!(stored.waits_since(made.id, 4), "waiting|t");
    for (user, id) in [(other, made.id), (user, PriceAlertId::generate())] {
        let none = stored.store.turn_on(user, id, below, at(5)).await;
        assert_eq!(code(none), Some("ALERT_NOT_FOUND"));
    }
    assert_eq!(stored.store.list(user).await.unwrap(), [on, kept]);
}

/// The two meet at the person's lock under `TRCK`, which each must take before it counts.
#[tokio::test]
async fn a_create_and_a_turning_on_at_once_at_49_leave_50_waiting() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    stored.give(user, 49, "NULL");
    let fired = {
        stored.give(user, 1, "now()");
        let listed = stored.store.list(user).await.unwrap();
        listed.into_iter().find(|one| one.fired_at.is_some())
    };
    let fired = fired.unwrap().id;
    let held = Held::count(&stored.ledger, "5452434B", user).await;
    let below = level("80000", AlertDirection::Below);
    let attempt = stored.attempt(PriceAlertId::generate(), "90000");

    let (made, on, ()) = tokio::join!(
        stored.store.create(user, attempt, at(1)),
        stored.store.turn_on(user, fired, below, at(1)),
        async {
            stored.ledger.waiting_for_a_lock(2).await;
            held.release().await;
        },
    );

    let mut codes = [code(made), code(on)];
    codes.sort_unstable();
    assert_eq!(codes, [None, Some("ALERT_LIMIT_REACHED")]);
    let listed = stored.store.list(user).await.unwrap();
    let waiting = listed.iter().filter(|one| one.fired_at.is_none());
    assert_eq!(waiting.count(), 50);
    // One of the 50 still takes another price.
    let waiting = listed.iter().find(|one| one.fired_at.is_none()).unwrap().id;
    stored
        .store
        .turn_on(user, waiting, below, at(2))
        .await
        .unwrap();
}

#[tokio::test]
async fn the_201st_alert_and_one_after_too_many_deletions_are_refused() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    stored.give(user, 199, "now()");
    let last = stored.made(user, 0).await;
    let create = |user| {
        let attempt = stored.attempt(PriceAlertId::generate(), "90000");
        stored.store.create(user, attempt, at(1))
    };
    assert_eq!(code(create(user).await), Some("ALERT_LIMIT_REACHED"));
    stored.store.delete(user, last.id, at(1)).await.unwrap();
    assert_eq!(code(create(user).await), None);

    stored.ledger.script(&format!(
        "INSERT INTO barras.record_claims (id, user_id, kind, deleted_at) \
         SELECT gen_random_uuid(), '{other}', 'price_alert', '{}' \
         FROM generate_series(1, {DELETED_LIMIT});",
        at(0)
    ));
    assert_eq!(code(create(other).await), Some("ALERT_LIMIT_REACHED"));
}

#[tokio::test]
async fn a_deletion_takes_the_persons_alert_alone_and_that_of_a_person_all_of_theirs() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let (gone, kept) = (stored.made(user, 0).await, stored.made(user, 1).await);
    stored.made(other, 0).await;
    for (user, id) in [(other, gone.id), (user, PriceAlertId::generate())] {
        let refused = stored.store.delete(user, id, at(2)).await;
        assert_eq!(code(refused), Some("ALERT_NOT_FOUND"));
    }
    assert_eq!(stored.count("record_claims"), "3");
    stored.store.delete(user, gone.id, at(2)).await.unwrap();
    assert_eq!(stored.store.list(user).await.unwrap(), [kept]);

    let delete = format!("DELETE FROM barras.users WHERE id = '{user}';");
    stored.ledger.script(&delete);

    assert_eq!(stored.count("price_alerts"), "1");
    let attempt = stored.attempt(PriceAlertId::generate(), "90000");
    let refused = stored.store.create(user, attempt, at(3)).await;
    assert_eq!(code(refused), Some("MARKETS_UNAVAILABLE"));
}

#[tokio::test]
async fn the_table_holds_no_alert_half_fired_nor_of_a_code_or_a_price_of_none() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    for (price, direction, state, fired_at, constraint) in [
        ("1", "above", "fired", "NULL", "price_alerts_fired_check"),
        ("1", "above", "waiting", "now()", "price_alerts_fired_check"),
        ("0", "above", "waiting", "NULL", "price_alerts_price_check"),
        ("1", "up", "waiting", "NULL", "price_alerts_direction_check"),
        ("1", "above", "on", "NULL", "price_alerts_state_check"),
    ] {
        let refused = stored.ledger.refusal(format!(
            "INSERT INTO barras.price_alerts (id, user_id, instrument_id, price, direction, state, \
                 turned_on_at, fired_at, created_at, updated_at) \
             VALUES (gen_random_uuid(), '{user}', '{BITCOIN}', {price}, '{direction}', '{state}', \
                 now(), {fired_at}, now(), now())"
        ));
        let expected = ("23514".to_owned(), constraint.to_owned());
        assert_eq!(refused.await, Some(expected));
    }
}

#[tokio::test]
async fn every_method_answers_unavailable_when_the_primary_is_out_of_reach() {
    let stored = Stored::start().await;
    let nowhere = out_of_reach();
    let connections = NonZeroU32::new(5).unwrap();
    let pools = Pools::new("barras-api", &nowhere, &nowhere, connections);
    let store = MarketsPriceAlertRepository::new(&pools);
    let (user, id) = (UserId::generate(), PriceAlertId::generate());

    let (listed, found, created, on, deleted) = tokio::join!(
        store.list(user),
        store.find(user, id),
        store.create(user, stored.attempt(id, "1"), at(0)),
        store.turn_on(user, id, level("1", AlertDirection::Above), at(0)),
        store.delete(user, id, at(0)),
    );

    for code in [
        code(listed),
        code(found),
        code(created),
        code(on),
        code(deleted),
    ] {
        assert_eq!(code, Some("MARKETS_UNAVAILABLE"));
    }
}
