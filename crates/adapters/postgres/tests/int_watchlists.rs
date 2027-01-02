//! Each person's lists in Postgres, against a real one in a container of each test's own, on the
//! catalog the migrations list: the order of the lists and of what each holds; a list made once
//! under its id; the limit, which two creates at once never pass; a change that is whole or none;
//! the deletions, of a list and of its person; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod ledger;

use std::num::NonZeroU32;

use barras_adapter_postgres::{MarketsWatchlistRepository, Pools};
use barras_kernel::claim::DELETED_LIMIT;
use barras_kernel::{AppError, InstrumentId, UserId};
use barras_markets::domain::claim::{Attempt, Made};
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::watchlist::{
    WatchedInstruments, Watchlist, WatchlistDetails, WatchlistId, WatchlistName,
};
use barras_markets::ports::WatchlistStore;
use ledger::{Held, Ledger, at, out_of_reach};
use uuid::Uuid;

/// Bitcoin and Global Dollar, by the ids their migration gives them.
const BITCOIN: InstrumentId = instrument(0x1);
const GLOBAL_DOLLAR: InstrumentId = instrument(0x7);
const ETHER: InstrumentId = instrument(0x3);

const fn instrument(n: u128) -> InstrumentId {
    InstrumentId::from_uuid(Uuid::from_u128(
        0x01a2_95e5_e000_7000_8000_0000_000a_0000 + n,
    ))
}

fn details(name: &str, instruments: &[InstrumentId]) -> WatchlistDetails {
    WatchlistDetails {
        name: WatchlistName::parse(name).unwrap(),
        instruments: WatchedInstruments::new(instruments.to_vec()).unwrap(),
    }
}

fn attempt(id: WatchlistId, details: WatchlistDetails) -> Attempt<WatchlistId, WatchlistDetails> {
    Attempt {
        id,
        sent: details.content(),
        judged: Ok(details),
    }
}

fn code<T>(answer: Result<T, MarketsError>) -> Option<&'static str> {
    answer.err().map(|error| error.code())
}

struct Stored {
    ledger: Ledger,
    store: MarketsWatchlistRepository,
}

impl Stored {
    async fn start() -> Self {
        let ledger = Ledger::start().await;
        Self {
            store: MarketsWatchlistRepository::new(&ledger.primary_alone()),
            ledger,
        }
    }

    /// A list the person made `minutes` past the tests' time.
    async fn made(&self, user: UserId, minutes: i64, details: WatchlistDetails) -> Watchlist {
        let attempt = attempt(WatchlistId::generate(), details);
        let made = self.store.create(user, attempt, at(minutes)).await;
        made.unwrap().into_record()
    }

    async fn lists(&self, user: UserId) -> Vec<Watchlist> {
        self.store.list(user).await.unwrap().lists
    }

    fn count(&self, table: &str) -> String {
        let count = format!("SELECT count(*) FROM barras.{table}");
        self.ledger.script(&count).trim().to_owned()
    }
}

#[tokio::test]
async fn the_lists_come_the_oldest_first_each_in_its_order_and_an_instrument_once() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    stored.ledger.script(&format!(
        "INSERT INTO barras.quotes_latest \
             VALUES ('{BITCOIN}', 88250.5, -1.25, 89900, 87010.25, 1204.55, 106301244.12, now()); \
         INSERT INTO barras.market_bars \
             SELECT '{BITCOIN}', '1h', date_trunc('hour', now()) - (26 - n) * interval '1 hour', \
                    n, n, n, n, 1 \
             FROM generate_series(1, 26) AS n; \
         INSERT INTO barras.market_bars \
             VALUES ('{BITCOIN}', '1m', date_trunc('minute', now()), 77, 77, 77, 77, 1); \
         UPDATE barras.instruments SET delisted_at = now() WHERE id = '{GLOBAL_DOLLAR}';"
    ));
    // Made later and kept first: the order is that of their times, not of the writes.
    let second = details("Dos", &[GLOBAL_DOLLAR, BITCOIN]);
    let second = stored.made(user, 2, second).await;
    let first = details("Uno", &[ETHER, GLOBAL_DOLLAR]);
    let first = stored.made(user, 1, first).await;
    let empty = stored.made(user, 3, details("Vacía", &[])).await;
    stored
        .made(other, 0, details("De otra", &[instrument(0x2)]))
        .await;

    let watched = stored.store.list(user).await.unwrap();

    assert_eq!(watched.lists, [first, second, empty]);
    let ids: Vec<_> = watched.instruments.iter().map(|one| one.id()).collect();
    assert_eq!(ids, [BITCOIN, ETHER, GLOBAL_DOLLAR]);
    let [bitcoin, ether, dollar] = watched.instruments.try_into().unwrap();
    let price = bitcoin.market.quote.map(|quote| quote.price.decimal());
    assert_eq!(price.unwrap().to_string(), "88250.5");
    let closes = bitcoin.sparkline.iter();
    let closes: Vec<_> = closes.map(|close| close.decimal().to_string()).collect();
    let expected: Vec<_> = (3..=26).map(|close| close.to_string()).collect();
    assert_eq!(closes, expected);
    assert_eq!((ether.market.quote, ether.sparkline), (None, vec![]));
    assert!(dollar.market.delisted_at.is_some());
}

#[tokio::test]
async fn a_list_is_made_once_and_a_repeat_answers_it_as_it_is_now() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let (id, sent) = (WatchlistId::generate(), details("Uno", &[ETHER, BITCOIN]));
    let create = |user, details| stored.store.create(user, attempt(id, details), at(0));

    let first = create(user, sent.clone()).await.unwrap();
    let made = Watchlist {
        id,
        details: sent.clone(),
    };
    assert_eq!(first, Made::First(made));
    let edited = Watchlist {
        id,
        details: details("Dos", &[BITCOIN]),
    };
    stored
        .store
        .edit(user, edited.clone(), at(1))
        .await
        .unwrap();
    let refused = Attempt {
        judged: Err(MarketsError::RecordIdNotValid),
        ..attempt(id, sent.clone())
    };
    let repeat = stored.store.create(user, refused, at(2)).await.unwrap();
    assert_eq!(repeat, Made::Repeat(edited.clone()));
    assert_eq!(stored.lists(user).await, [edited]);

    for (user, details) in [(user, details("Otra", &[])), (other, sent.clone())] {
        let taken = create(user, details).await;
        assert_eq!(code(taken), Some("RECORD_ID_TAKEN"));
    }
    stored.store.delete(user, id, at(3)).await.unwrap();
    assert_eq!(code(create(user, sent).await), Some("RECORD_DELETED"));
    assert_eq!(stored.count("watchlist_items"), "0");
}

#[tokio::test]
async fn a_list_refused_leaves_nothing_and_its_id_free() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let id = WatchlistId::generate();
    let unknown = details("Una", &[BITCOIN, InstrumentId::generate()]);
    let refused = stored.store.create(user, attempt(id, unknown), at(0)).await;
    assert_eq!(code(refused), Some("INSTRUMENT_NOT_FOUND"));
    let judged = Attempt {
        judged: Err(MarketsError::RecordIdNotValid),
        ..attempt(id, details("Una", &[]))
    };
    let refused = stored.store.create(user, judged, at(0)).await;
    assert_eq!(code(refused), Some("VALIDATION_FAILED"));
    for table in ["watchlists", "watchlist_items", "record_claims"] {
        assert_eq!(stored.count(table), "0", "{table}");
    }
    let made = attempt(id, details("Una", &[BITCOIN]));
    let made = stored.store.create(user, made, at(0)).await.unwrap();
    assert!(matches!(made, Made::First(_)));
}

#[tokio::test]
async fn a_change_is_whole_or_none_and_the_persons_own() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let kept = stored.made(user, 0, details("Fija", &[BITCOIN])).await;
    let made = stored
        .made(user, 1, details("Uno", &[BITCOIN, ETHER, GLOBAL_DOLLAR]))
        .await;
    let edit = |user, id, details| stored.store.edit(user, Watchlist { id, details }, at(2));

    // The same instruments in another order, and one less.
    let changed = details("Dos", &[GLOBAL_DOLLAR, BITCOIN]);
    let edited = edit(user, made.id, changed.clone()).await.unwrap();
    assert_eq!((edited.id, &edited.details), (made.id, &changed));
    assert_eq!(stored.lists(user).await, [kept.clone(), edited.clone()]);

    let unknown = details("Tres", &[ETHER, InstrumentId::generate()]);
    let refused = edit(user, made.id, unknown).await;
    assert_eq!(code(refused), Some("INSTRUMENT_NOT_FOUND"));
    for (user, id) in [(other, made.id), (user, WatchlistId::generate())] {
        let refused = edit(user, id, details("Tres", &[])).await;
        assert_eq!(code(refused), Some("WATCHLIST_NOT_FOUND"));
    }
    assert_eq!(stored.lists(user).await, [kept, edited]);
}

#[tokio::test]
async fn a_deletion_takes_the_persons_list_alone_and_one_of_none_claims_nothing() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let gone = stored.made(user, 0, details("Uno", &[BITCOIN])).await;
    let kept = stored.made(user, 1, details("Dos", &[ETHER])).await;
    for (user, id) in [(other, gone.id), (user, WatchlistId::generate())] {
        let refused = stored.store.delete(user, id, at(2)).await;
        assert_eq!(code(refused), Some("WATCHLIST_NOT_FOUND"));
    }
    assert_eq!(stored.count("record_claims"), "2");

    stored.store.delete(user, gone.id, at(2)).await.unwrap();

    assert_eq!(stored.lists(user).await, [kept]);
    let again = stored.store.delete(user, gone.id, at(3)).await;
    assert_eq!(code(again), Some("WATCHLIST_NOT_FOUND"));
}

/// The two meet at the person's lock under `TRCK`, which a create must take before it counts.
#[tokio::test]
async fn two_creates_at_once_at_9_leave_the_person_with_10() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    for _ in 0..9 {
        stored.made(user, 0, details("Una", &[])).await;
    }
    let held = Held::count(&stored.ledger, "5452434B", user).await;
    let create = || {
        let attempt = attempt(WatchlistId::generate(), details("Otra", &[]));
        stored.store.create(user, attempt, at(1))
    };

    // Another person's does not wait for this one's.
    stored.made(other, 0, details("Una", &[])).await;
    let (one, two, ()) = tokio::join!(create(), create(), async {
        stored.ledger.waiting_for_a_lock(2).await;
        held.release().await;
    });

    let mut codes = [code(one), code(two)];
    codes.sort_unstable();
    assert_eq!(codes, [None, Some("WATCHLIST_LIMIT_REACHED")]);
    assert_eq!(stored.lists(user).await.len(), 10);
}

#[tokio::test]
async fn whoever_deleted_too_many_records_makes_no_list() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    stored.ledger.script(&format!(
        "INSERT INTO barras.record_claims (id, user_id, kind, deleted_at) \
         SELECT gen_random_uuid(), '{user}', 'watchlist', '{}' \
         FROM generate_series(1, {DELETED_LIMIT});",
        at(0)
    ));
    let attempt = attempt(WatchlistId::generate(), details("Una", &[]));
    let refused = stored.store.create(user, attempt, at(0)).await;
    assert_eq!(code(refused), Some("WATCHLIST_LIMIT_REACHED"));
}

#[tokio::test]
async fn deleting_a_person_deletes_their_lists_alone_and_they_make_no_more() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    for person in [user, other] {
        stored.made(person, 0, details("Una", &[BITCOIN])).await;
    }
    let delete = format!("DELETE FROM barras.users WHERE id = '{user}';");
    stored.ledger.script(&delete);

    assert_eq!(stored.count("watchlist_items"), "1");
    assert_eq!(stored.lists(other).await.len(), 1);
    let attempt = attempt(WatchlistId::generate(), details("Una", &[]));
    let refused = stored.store.create(user, attempt, at(1)).await;
    assert_eq!(code(refused), Some("MARKETS_UNAVAILABLE"));
}

#[tokio::test]
async fn every_method_answers_unavailable_when_the_primary_is_out_of_reach() {
    let nowhere = out_of_reach();
    let one = NonZeroU32::new(4).unwrap();
    let pools = Pools::new("barras-api", &nowhere, &nowhere, one);
    let store = MarketsWatchlistRepository::new(&pools);
    let (user, id) = (UserId::generate(), WatchlistId::generate());
    let list = Watchlist {
        id,
        details: details("Una", &[]),
    };

    let (listed, created, edited, deleted) = tokio::join!(
        store.list(user),
        store.create(user, attempt(id, details("Una", &[])), at(0)),
        store.edit(user, list, at(0)),
        store.delete(user, id, at(0)),
    );

    for code in [code(listed), code(created), code(edited), code(deleted)] {
        assert_eq!(code, Some("MARKETS_UNAVAILABLE"));
    }
}
