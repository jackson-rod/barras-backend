//! A record made once however many times its request arrives (BAR-43 spec §3.16; ADR-0056), against a
//! real Postgres in a container of each test's own, with the locks a test holds so that the tries
//! meet: two at once, one beside a deletion, one whose first try is refused; what each leaves in
//! `barras.record_claims`; the records made with no claim; and the CHECKs of the table.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod ledger;

use std::pin::Pin;

use barras_adapter_postgres::{
    CapitalInvestmentRepository, CapitalTransactionRepository, CapitalTransferRepository,
};
use barras_capital::domain::account::{AccountChange, AccountId, NewAccount};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::balance::Balance;
use barras_capital::domain::category_choice::{CategoryChoice, DefaultCategory};
use barras_capital::domain::claim::{Attempt, Made, RecordKind};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::investment::{InvestmentId, NewInvestment};
use barras_capital::domain::movement::{Movement, MovementFigures, MovementId};
use barras_capital::domain::movement_account::NamedAccount;
use barras_capital::domain::movement_kind::MovementKind;
use barras_capital::domain::name::Name;
use barras_capital::domain::note::Note;
use barras_capital::domain::quantity::{Quantity, UnitPrice};
use barras_capital::domain::transaction::{TransactionDetails, TransactionId};
use barras_capital::domain::transfer::{NewTransfer, TransferAccounts, TransferId, Transferred};
use barras_capital::ports::{
    AccountStore, InvestmentStore, Recorded, TransactionRecorded, TransactionStore, TransferStore,
};
use barras_capital::testing::{
    account_attempt, investment_attempt, movement_attempt, transaction_attempt, transfer_attempt,
};
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{Currency, ExpenseCategory, Institution, UserId};
use time::{Duration, OffsetDateTime};
use tokio::task::JoinHandle;
use uuid::Uuid;

use ledger::{Held, Ledger, at, code, units};

/// The kinds of record a person deletes, each with the table that holds it.
const DELETED: [(RecordKind, &str); 3] = [
    (RecordKind::Transaction, "transactions"),
    (RecordKind::Transfer, "transfers"),
    (RecordKind::Movement, "investment_movements"),
];

/// A record of any kind, with what its write answers beside it.
#[derive(Debug, Clone, PartialEq)]
enum Record {
    Transaction(TransactionRecorded),
    Transfer(Transferred),
    Movement(Recorded),
}

type Written = Result<Made<Record>, CapitalError>;
type Writing<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// The claims of `$1`: whose, of what kind, whether a digest is kept, and when it was deleted.
const CLAIMS: &str = "SELECT user_id, kind, digest IS NOT NULL, deleted_at \
                      FROM barras.record_claims WHERE id = $1";

type ClaimRow = (Uuid, String, bool, Option<OffsetDateTime>);

struct Stored {
    ledger: Ledger,
    transactions: CapitalTransactionRepository,
    transfers: CapitalTransferRepository,
    investments: CapitalInvestmentRepository,
}

/// A person with two accounts of 100 pesos and an investment that holds nothing.
#[derive(Clone, Copy)]
struct Person {
    user: UserId,
    account: AccountId,
    other: AccountId,
    coins: InvestmentId,
}

/// `attempt` as its use case hands it when it refuses what it carries.
fn refused<I, T>(attempt: Attempt<I, T>) -> Attempt<I, T> {
    Attempt {
        judged: Err(CapitalError::TransactionDateNotValid),
        ..attempt
    }
}

fn written<T>(answer: Result<Made<T>, CapitalError>, record: fn(T) -> Record) -> Written {
    answer.map(|made| match made {
        Made::First(made) => Made::First(record(made)),
        Made::Repeat(made) => Made::Repeat(record(made)),
    })
}

impl Stored {
    async fn start() -> Self {
        let ledger = Ledger::start().await;
        Self {
            transactions: CapitalTransactionRepository::new(&ledger.pools),
            transfers: CapitalTransferRepository::new(&ledger.pools),
            investments: CapitalInvestmentRepository::new(&ledger.pools),
            ledger,
        }
    }

    async fn person(&self) -> Person {
        let user = self.ledger.user().await;
        let coins = investment_attempt(coins(Uuid::now_v7(), "Bitcoin"));
        let coins = self.investments.create(user, coins, at(0)).await;
        let coins = coins.unwrap().into_record().id;
        Person {
            user,
            account: self.ledger.account(user, 100).await,
            other: self.ledger.account(user, 100).await,
            coins,
        }
    }

    /// A try at a record of `kind` that takes `amount` out of the person's account, refused by its
    /// use case or not.
    fn trying(
        &self,
        kind: RecordKind,
        person: Person,
        id: Uuid,
        amount: i64,
        is_refused: bool,
    ) -> Writing<Written> {
        let Person {
            user,
            account,
            other,
            coins,
        } = person;
        match kind {
            RecordKind::Transaction => {
                let id = TransactionId::from_uuid(id);
                let mut attempt = transaction_attempt(id, expense(account, amount));
                if is_refused {
                    attempt = refused(attempt);
                }
                let store = self.transactions.clone();
                Box::pin(async move {
                    let answer = store.record(user, attempt, at(1)).await;
                    written(answer, Record::Transaction)
                })
            }
            RecordKind::Transfer => {
                let new = NewTransfer {
                    accounts: TransferAccounts::new(account, other).unwrap(),
                    sent: Amount::new(units(amount)).unwrap(),
                    received: None,
                    occurred_at: at(0),
                    note: None,
                };
                let mut attempt = transfer_attempt(TransferId::from_uuid(id), new);
                if is_refused {
                    attempt = refused(attempt);
                }
                let store = self.transfers.clone();
                Box::pin(async move {
                    let answer = store.record(user, attempt, at(1)).await;
                    written(answer, Record::Transfer)
                })
            }
            RecordKind::Movement => {
                let figures = MovementFigures::Trade {
                    quantity: Quantity::new(units(1)).unwrap(),
                    unit_price: UnitPrice::new(units(amount)).unwrap(),
                };
                let id = MovementId::from_uuid(id);
                let buy = Movement::new(id, MovementKind::Buy, at(0), figures).unwrap();
                let named = Some(NamedAccount {
                    id: account,
                    amount: None,
                });
                let mut attempt = movement_attempt(coins, buy, named);
                if is_refused {
                    attempt = refused(attempt);
                }
                let store = self.investments.clone();
                Box::pin(async move {
                    let answer = store.record(user, coins, attempt, named, at(1)).await;
                    written(answer, Record::Movement)
                })
            }
            RecordKind::Account
            | RecordKind::Investment
            | RecordKind::Goal
            | RecordKind::Contribution
            | RecordKind::Watchlist
            | RecordKind::PriceAlert => unreachable!("no write of these tests deletes one"),
        }
    }

    async fn record(&self, kind: RecordKind, person: Person, id: Uuid, amount: i64) -> Written {
        self.trying(kind, person, id, amount, false).await
    }

    /// A try that goes on while the test does.
    fn recording(
        &self,
        kind: RecordKind,
        person: Person,
        id: Uuid,
        amount: i64,
    ) -> JoinHandle<Written> {
        tokio::spawn(self.trying(kind, person, id, amount, false))
    }

    /// The code that refuses the deletion of the record, if any does.
    fn deleting(
        &self,
        kind: RecordKind,
        person: Person,
        id: Uuid,
    ) -> JoinHandle<Option<&'static str>> {
        let Person { user, coins, .. } = person;
        let (transactions, transfers, investments) = (
            self.transactions.clone(),
            self.transfers.clone(),
            self.investments.clone(),
        );
        tokio::spawn(async move {
            match kind {
                RecordKind::Transaction => {
                    let id = TransactionId::from_uuid(id);
                    code(&transactions.delete(user, id, at(2)).await)
                }
                RecordKind::Transfer => {
                    let id = TransferId::from_uuid(id);
                    code(&transfers.delete(user, id, at(2)).await)
                }
                RecordKind::Movement => {
                    let id = MovementId::from_uuid(id);
                    code(&investments.delete(user, coins, id, at(2)).await)
                }
                RecordKind::Account
                | RecordKind::Investment
                | RecordKind::Goal
                | RecordKind::Contribution
                | RecordKind::Watchlist
                | RecordKind::PriceAlert => unreachable!("no write of these tests deletes one"),
            }
        })
    }

    async fn delete(&self, kind: RecordKind, person: Person, id: Uuid) -> Option<&'static str> {
        self.deleting(kind, person, id).await.unwrap()
    }

    async fn claim(&self, id: Uuid) -> Option<ClaimRow> {
        let claim = sqlx::query_as(CLAIMS).bind(id);
        claim
            .fetch_optional(&mut self.ledger.connect().await)
            .await
            .unwrap()
    }

    /// Writes a claim as SQL alone can: `rest` is its kind, its digest and when it was deleted.
    async fn claimed(&self, user: UserId, rest: &str) -> (Uuid, Option<(String, String)>) {
        let id = Uuid::now_v7();
        let refusal = self.ledger.refusal(format!(
            "INSERT INTO barras.record_claims (id, user_id, kind, digest, deleted_at) \
             VALUES ('{id}', '{}', {rest})",
            user.as_uuid()
        ));
        (id, refusal.await)
    }

    /// What the person's account holds.
    async fn left(&self, person: Person) -> i64 {
        i64::try_from(self.ledger.balance(person.account).await).unwrap()
    }
}

fn expense(account: AccountId, amount: i64) -> TransactionDetails {
    TransactionDetails {
        account,
        amount: Amount::new(units(amount)).unwrap(),
        category: CategoryChoice::Default(DefaultCategory::Expense(ExpenseCategory::Dining)),
        occurred_at: at(0),
        note: Some(Note::parse("Almuerzo").unwrap()),
    }
}

/// Whether the try made the record, for the one that did and the one that found it made.
fn is_first(written: &Written) -> bool {
    matches!(written.as_ref().unwrap(), Made::First(_))
}

/// Holds the row of the record, and whatever waits for it.
async fn held(stored: &Stored, table: &str, id: Uuid) -> Held {
    let statement = format!("SELECT FROM barras.{table} WHERE id = ANY($1) FOR UPDATE");
    Held::on(&stored.ledger, &statement, &[id]).await
}

#[tokio::test]
async fn two_tries_at_once_record_once_and_the_second_answers_the_first_s_record() {
    let stored = Stored::start().await;
    for (kind, _) in DELETED {
        let person = stored.person().await;
        let id = Uuid::now_v7();
        let held = Held::accounts(&stored.ledger, &[person.account]).await;
        let first = stored.recording(kind, person, id, 30);
        stored.ledger.waiting_for_a_lock(1).await;
        let second = stored.recording(kind, person, id, 30);
        stored.ledger.waiting_for_a_lock(2).await;
        held.release().await;

        let (first, second) = (first.await.unwrap(), second.await.unwrap());

        assert!(is_first(&first) && !is_first(&second), "{kind:?}");
        let (first, second) = (first.unwrap(), second.unwrap());
        assert_eq!(first.into_record(), second.into_record());
        assert_eq!(stored.left(person).await, 70, "{kind:?}");
        let kept = (person.user.as_uuid(), kind.code().to_owned(), true, None);
        assert_eq!(stored.claim(id).await, Some(kept));
    }
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_try_that_waits_for_one_refused_is_the_first() {
    let stored = Stored::start().await;
    for (kind, _) in DELETED {
        let person = stored.person().await;
        let closed = stored.ledger.account(person.user, 0).await;
        let id = Uuid::now_v7();
        let archived = "UPDATE barras.accounts SET archived_at = now() WHERE id = ANY($1)";
        let held = Held::on(&stored.ledger, archived, &[closed.as_uuid()]).await;
        let of_closed = Person {
            account: closed,
            ..person
        };
        let refused = stored.recording(kind, of_closed, id, 30);
        stored.ledger.waiting_for_a_lock(1).await;
        let corrected = stored.recording(kind, person, id, 30);
        stored.ledger.waiting_for_a_lock(2).await;
        held.release().await;

        let refused = refused.await.unwrap();
        assert_eq!(code(&refused), Some("ACCOUNT_NOT_FOUND"), "{kind:?}");
        assert!(is_first(&corrected.await.unwrap()), "{kind:?}");
        assert_eq!(stored.left(person).await, 70, "{kind:?}");
    }
}

#[tokio::test]
async fn a_refused_try_leaves_no_claim() {
    let stored = Stored::start().await;
    for (kind, _) in DELETED {
        let person = stored.person().await;
        let id = Uuid::now_v7();
        let missing = Person {
            account: AccountId::generate(),
            ..person
        };
        let refused = stored.record(kind, missing, id, 30).await;
        assert_eq!(code(&refused), Some("ACCOUNT_NOT_FOUND"), "{kind:?}");
        let refused = stored.trying(kind, person, id, 30, true).await;
        assert_eq!(code(&refused), Some("TRANSACTION_DATE_NOT_VALID"));

        assert_eq!(stored.claim(id).await, None);
        assert!(is_first(&stored.record(kind, person, id, 30).await));
    }
}

// What refuses a first try is not asked of a repeat: not what its use case judged, nor whether its
// accounts and its investment are archived since. The balances it answers are those of now.
#[tokio::test]
async fn a_repeat_answers_the_record_as_it_is_now_whatever_would_refuse_a_new_one() {
    let stored = Stored::start().await;
    for (kind, _) in DELETED {
        let person = stored.person().await;
        let id = Uuid::now_v7();
        stored.record(kind, person, id, 30).await.unwrap();
        // Emptied by hand and by sales, then archived.
        let person_s = [person.user.as_uuid()];
        for emptied in [
            "UPDATE barras.accounts \
             SET opening_balance = opening_balance - balance, balance = 0, archived_at = now() \
             WHERE user_id = ANY($1)",
            "UPDATE barras.investments SET quantity = 0, value = 0, archived_at = now() \
             WHERE user_id = ANY($1)",
        ] {
            stored.ledger.run(emptied, &person_s).await;
        }

        let repeat = stored.trying(kind, person, id, 30, true).await;

        let Made::Repeat(record) = repeat.unwrap() else {
            panic!("{kind:?}: a repeat");
        };
        let account = match record {
            Record::Transaction(recorded) => {
                assert_eq!(recorded.transaction.id.as_uuid(), id);
                assert_eq!(recorded.accounts.left, None);
                recorded.accounts.account
            }
            Record::Transfer(done) => {
                assert_eq!(done.transfer.id.as_uuid(), id);
                assert_eq!(done.sides.to.id, person.other);
                assert_eq!(done.sides.to.balance.amount(), units(0));
                done.sides.from
            }
            Record::Movement(recorded) => {
                assert_eq!(recorded.movement.id().as_uuid(), id);
                assert_eq!(recorded.investment.value.amount(), units(0));
                recorded.account.unwrap()
            }
        };
        assert_eq!(account.id, person.account);
        assert_eq!(account.balance.amount(), units(0), "{kind:?}");
        assert_eq!(stored.left(person).await, 0, "{kind:?}");
    }
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_repeat_after_an_edit_answers_the_transaction_as_edited() {
    let stored = Stored::start().await;
    let person = stored.person().await;
    let (kind, id) = (RecordKind::Transaction, Uuid::now_v7());
    stored.record(kind, person, id, 30).await.unwrap();
    let details = expense(person.other, 100);
    let edited = TransactionId::from_uuid(id);
    let edited = stored
        .transactions
        .edit(person.user, edited, details, at(2))
        .await;
    let mut edited = edited.unwrap();
    edited.accounts.left = None;
    let archived = stored
        .ledger
        .accounts
        .archive(person.user, person.other, at(3));
    archived.await.unwrap();

    let repeat = stored.record(kind, person, id, 30).await;

    assert_eq!(repeat.unwrap(), Made::Repeat(Record::Transaction(edited)));
    assert_eq!(stored.left(person).await, 100);
    stored.ledger.assert_adds_up().await;
}

// Both ways, so that whichever of the two accounts has the lower id is each side once.
#[tokio::test]
async fn a_repeat_of_a_transfer_answers_each_account_on_its_own_side() {
    let stored = Stored::start().await;
    let person = stored.person().await;
    let back = Person {
        account: person.other,
        other: person.account,
        ..person
    };
    for person in [person, back] {
        let id = Uuid::now_v7();
        let first = stored.record(RecordKind::Transfer, person, id, 30).await;
        let repeat = stored.record(RecordKind::Transfer, person, id, 30).await;
        let first = first.unwrap().into_record();
        assert_eq!(repeat.unwrap(), Made::Repeat(first));
    }
}

#[tokio::test]
async fn an_id_of_other_content_of_another_person_or_of_another_kind_is_taken() {
    let stored = Stored::start().await;
    let (person, other) = (stored.person().await, stored.person().await);
    for (kind, _) in DELETED {
        let id = Uuid::now_v7();
        stored.record(kind, person, id, 30).await.unwrap();
        let left = stored.left(person).await;
        let theirs = Person {
            user: other.user,
            ..person
        };
        for (person, amount) in [(person, 31), (other, 30), (theirs, 30)] {
            let taken = stored.record(kind, person, id, amount).await;
            assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"), "{kind:?}");
        }
        for (another, _) in DELETED.into_iter().filter(|(another, _)| *another != kind) {
            let taken = stored.record(another, person, id, 30).await;
            assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"), "{another:?}");
        }
        assert_eq!(stored.delete(kind, person, id).await, None);
        let taken = stored.record(kind, other, id, 30).await;
        assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"), "{kind:?}");
        assert_eq!(stored.left(person).await, left + 30, "{kind:?}");
    }
    assert_eq!(stored.left(other).await, 100);
}

#[tokio::test]
async fn a_deleted_record_keeps_its_id_and_nothing_of_what_was_sent() {
    let stored = Stored::start().await;
    for (kind, _) in DELETED {
        let person = stored.person().await;
        let id = Uuid::now_v7();
        stored.record(kind, person, id, 30).await.unwrap();
        assert_eq!(stored.delete(kind, person, id).await, None);

        let (user, kind_code) = (person.user.as_uuid(), kind.code().to_owned());
        let gone = (user, kind_code, false, Some(at(2)));
        assert_eq!(stored.claim(id).await, Some(gone));
        for amount in [30, 31] {
            let again = stored.record(kind, person, id, amount).await;
            assert_eq!(code(&again), Some("RECORD_DELETED"), "{kind:?}");
        }
        assert_eq!(stored.left(person).await, 100, "{kind:?}");
        let again = stored.delete(kind, person, id).await;
        assert!(again.unwrap().ends_with("_NOT_FOUND"), "{again:?}");
    }
}

#[tokio::test]
async fn a_repeat_that_meets_a_deletion_answers_deleted() {
    let stored = Stored::start().await;
    for (kind, table) in DELETED {
        let person = stored.person().await;
        let id = Uuid::now_v7();
        stored.record(kind, person, id, 30).await.unwrap();
        let held = held(&stored, table, id).await;
        let deletion = stored.deleting(kind, person, id);
        stored.ledger.waiting_for_a_lock(1).await;
        let repeat = stored.recording(kind, person, id, 30);
        stored.ledger.waiting_for_a_lock(2).await;
        held.release().await;

        assert_eq!(deletion.await.unwrap(), None, "{kind:?}");
        let repeat = repeat.await.unwrap();
        assert_eq!(code(&repeat), Some("RECORD_DELETED"), "{kind:?}");
        assert_eq!(stored.left(person).await, 100, "{kind:?}");
    }
}

#[tokio::test]
async fn a_deletion_that_meets_a_repeat_waits_and_the_repeat_answers_the_record() {
    let stored = Stored::start().await;
    for (kind, _) in DELETED {
        let person = stored.person().await;
        let id = Uuid::now_v7();
        stored.record(kind, person, id, 30).await.unwrap();
        let held = Held::accounts(&stored.ledger, &[person.account]).await;
        let repeat = stored.recording(kind, person, id, 30);
        stored.ledger.waiting_for_a_lock(1).await;
        // The repeat holds the claim it read, before it reaches the record: what keeps the deletion
        // from coming between the two.
        let free = format!("SELECT FROM barras.record_claims WHERE id = '{id}' FOR UPDATE NOWAIT");
        let locked = stored.ledger.refusal(free).await;
        assert_eq!(locked.unwrap().0, "55P03", "{kind:?}");
        let deletion = stored.deleting(kind, person, id);
        stored.ledger.waiting_for_a_lock(2).await;
        held.release().await;

        assert!(!is_first(&repeat.await.unwrap()), "{kind:?}");
        assert_eq!(deletion.await.unwrap(), None, "{kind:?}");
        assert_eq!(stored.left(person).await, 100, "{kind:?}");
    }
}

// The purge holds the person first, then reaches every row of theirs, the claims among them.
#[tokio::test]
async fn a_try_waits_for_who_holds_the_person_with_nothing_the_purge_reaches() {
    let stored = Stored::start().await;
    for (kind, table) in DELETED {
        let person = stored.person().await;
        let id = Uuid::now_v7();
        stored.record(kind, person, id, 30).await.unwrap();
        let purge = Held::person(&stored.ledger, person.user).await;
        let first = stored.recording(kind, person, Uuid::now_v7(), 30);
        let repeat = stored.recording(kind, person, id, 30);
        let deletion = stored.deleting(kind, person, id);
        stored.ledger.waiting_for_a_lock(3).await;
        let tables = ["record_claims", table, "accounts", "investments"];
        purge.purge(person.user, &tables).await;

        for refused in [
            code(&first.await.unwrap()),
            code(&repeat.await.unwrap()),
            deletion.await.unwrap(),
        ] {
            assert!(refused.unwrap().ends_with("_NOT_FOUND"), "{refused:?}");
        }
        assert_eq!(stored.claim(id).await, None);
    }
}

// As those made before the table was, and those of a seed.
#[tokio::test]
async fn a_record_with_no_claim_holds_its_id_and_its_deletion_claims_it() {
    let stored = Stored::start().await;
    for (kind, _) in DELETED {
        let (person, other) = (stored.person().await, stored.person().await);
        let id = Uuid::now_v7();
        stored.record(kind, person, id, 30).await.unwrap();
        let forget = "DELETE FROM barras.record_claims WHERE id = ANY($1)";
        stored.ledger.run(forget, &[id]).await;

        for person in [person, other] {
            let taken = stored.record(kind, person, id, 30).await;
            assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"), "{kind:?}");
        }
        assert_eq!(stored.claim(id).await, None);
        assert_eq!(stored.left(person).await, 70, "{kind:?}");
        assert_eq!(stored.left(other).await, 100, "{kind:?}");

        assert_eq!(stored.delete(kind, person, id).await, None);
        let again = stored.record(kind, person, id, 30).await;
        assert_eq!(code(&again), Some("RECORD_DELETED"), "{kind:?}");
    }
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_deletion_that_finds_no_record_changes_no_claim() {
    let stored = Stored::start().await;
    let (person, other) = (stored.person().await, stored.person().await);
    for (kind, _) in DELETED {
        let (id, unknown) = (Uuid::now_v7(), Uuid::now_v7());
        stored.record(kind, person, id, 30).await.unwrap();
        let kept = stored.claim(id).await;
        let mut refused = vec![
            stored.delete(kind, other, id).await,
            stored.delete(kind, person, unknown).await,
        ];
        for (another, _) in DELETED.into_iter().filter(|(another, _)| *another != kind) {
            refused.push(stored.delete(another, person, id).await);
        }
        for code in refused {
            assert!(code.unwrap().ends_with("_NOT_FOUND"), "{kind:?}: {code:?}");
        }
        assert_eq!(stored.claim(id).await, kept);
        assert_eq!(stored.claim(unknown).await, None);
    }
}

#[tokio::test]
async fn a_deletion_clears_the_person_s_claims_deleted_over_91_days_ago_and_no_other() {
    let stored = Stored::start().await;
    let (person, other) = (stored.person().await, stored.person().await);
    let last_day = at(2) - Duration::days(91);
    let before = last_day - Duration::microseconds(1);
    for (kind, _) in DELETED {
        let id = Uuid::now_v7();
        stored.record(kind, person, id, 30).await.unwrap();
        let mut claims = Vec::new();
        for (user, deleted_at, is_kept) in [
            (person.user, before, false),
            (person.user, last_day, true),
            (other.user, before, true),
        ] {
            let rest = format!("'account', NULL, '{deleted_at}'");
            let (id, refusal) = stored.claimed(user, &rest).await;
            assert_eq!(refusal, None);
            claims.push((id, is_kept));
        }

        assert_eq!(stored.delete(kind, person, id).await, None);

        for (id, is_kept) in claims {
            assert_eq!(stored.claim(id).await.is_some(), is_kept, "{kind:?}");
        }
    }
}

/// Gives the person of `$1` `count` claims of records deleted at `at`, a microsecond apart from the
/// last back.
async fn deleted_before(stored: &Stored, person: Person, count: usize, at: OffsetDateTime) {
    let fill = format!(
        "INSERT INTO barras.record_claims (id, user_id, kind, deleted_at) \
         SELECT uuidv7(), person, 'transfer', \
                '{at}'::timestamptz - n * interval '1 microsecond' \
         FROM unnest($1) AS person, generate_series(1, {count}) AS n"
    );
    stored.ledger.run(&fill, &[person.user.as_uuid()]).await;
}

/// When each deleted claim of the person was deleted, the oldest first.
async fn deletions(stored: &Stored, person: Person) -> Vec<OffsetDateTime> {
    let read = "SELECT deleted_at FROM barras.record_claims \
                WHERE user_id = $1 AND deleted_at IS NOT NULL ORDER BY deleted_at";
    sqlx::query_scalar(read)
        .bind(person.user.as_uuid())
        .fetch_all(&mut stored.ledger.connect().await)
        .await
        .unwrap()
}

// A loop of records and deletions leaves one claim each time, so it is stopped: at 100,000 deleted in
// 91 days a new record waits, while nothing else is refused.
#[tokio::test]
async fn a_person_who_deleted_100000_records_makes_no_other_until_their_claims_expire() {
    let stored = Stored::start().await;
    let person = stored.person().await;
    let limits = [
        (RecordKind::Transaction, "TRANSACTION_LIMIT_REACHED"),
        (RecordKind::Transfer, "TRANSFER_LIMIT_REACHED"),
        (RecordKind::Movement, "MOVEMENT_LIMIT_REACHED"),
    ];
    let mut made = Vec::new();
    for (kind, _) in limits {
        let id = Uuid::now_v7();
        stored.record(kind, person, id, 1).await.unwrap();
        made.push(id);
    }
    deleted_before(&stored, person, 99_999, at(0)).await;
    let last = Uuid::now_v7();
    let kind = RecordKind::Transaction;
    stored.record(kind, person, last, 1).await.unwrap();
    assert_eq!(stored.delete(kind, person, last).await, None);

    for ((kind, code_of), id) in limits.into_iter().zip(&made) {
        let refused = stored.record(kind, person, Uuid::now_v7(), 1).await;
        assert_eq!(code(&refused), Some(code_of));
        let repeat = stored.record(kind, person, *id, 1).await;
        assert!(!is_first(&repeat), "{kind:?}");
    }
    let other = stored.person().await;
    let theirs = stored.record(kind, other, Uuid::now_v7(), 1).await;
    assert!(is_first(&theirs));
    // A deletion is never refused, though it leaves one more.
    assert_eq!(stored.delete(kind, person, made[0]).await, None);
    let refused = stored.record(kind, person, Uuid::now_v7(), 1).await;
    assert_eq!(code(&refused), Some("TRANSACTION_LIMIT_REACHED"));

    // Expired, they count no more, however many are still to be cleared.
    let expire = "UPDATE barras.record_claims SET deleted_at = deleted_at - interval '92 days' \
                  WHERE user_id = ANY($1)";
    let ids = [person.user.as_uuid()];
    stored.ledger.run(expire, &ids).await;
    for (kind, _) in limits {
        let first = stored.record(kind, person, Uuid::now_v7(), 1).await;
        assert!(is_first(&first), "{kind:?}");
    }
    assert_eq!(deletions(&stored, person).await.len(), 100_001 - 3_000);
}

#[tokio::test]
async fn a_step_clears_the_1000_oldest_of_the_claims_that_expired() {
    let stored = Stored::start().await;
    let person = stored.person().await;
    let expired = at(0) - Duration::days(92);
    deleted_before(&stored, person, 2_500, expired).await;
    let all = deletions(&stored, person).await;
    let (kind, id) = (RecordKind::Transfer, Uuid::now_v7());

    stored.record(kind, person, id, 1).await.unwrap();
    assert_eq!(deletions(&stored, person).await, all[1_000..]);
    assert_eq!(stored.delete(kind, person, id).await, None);

    let mut left = all[2_000..].to_vec();
    left.push(at(2));
    assert_eq!(deletions(&stored, person).await, left);
}

/// An account of the person's as an app sends it, under `id`.
fn savings(id: Uuid, cents: i64) -> NewAccount {
    NewAccount {
        id: AccountId::from_uuid(id),
        name: Name::parse("Ahorros").unwrap(),
        kind: AccountKind::Bank,
        institution: Some(Institution::Nu),
        currency: Currency::COP,
        balance: Balance::new(units(cents)).unwrap(),
    }
}

/// An investment of the person's as an app sends it, under `id`.
fn coins(id: Uuid, name: &str) -> NewInvestment {
    NewInvestment {
        id: InvestmentId::from_uuid(id),
        name: Name::parse(name).unwrap(),
        class: AssetClass::Crypto,
        institution: Institution::Binance,
        currency: Currency::COP,
        instrument: None,
    }
}

// The tries at once meet at the unique key, before the lock that orders the person's creates.
#[tokio::test]
async fn an_account_and_an_investment_sent_at_once_are_opened_once() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let (account, investment) = (Uuid::now_v7(), Uuid::now_v7());
    let open = || {
        stored
            .ledger
            .accounts
            .create(user, account_attempt(savings(account, 5)), at(0))
    };
    let invest = || {
        stored
            .investments
            .create(user, investment_attempt(coins(investment, "BTC")), at(0))
    };

    let (one, two) = tokio::join!(open(), open());
    let (one, two) = (one.unwrap(), two.unwrap());
    let firsts = [&one, &two].map(|made| matches!(made, Made::First(_)));
    assert_ne!(firsts[0], firsts[1]);
    assert_eq!(one.into_record(), two.into_record());

    let (one, two) = tokio::join!(invest(), invest());
    let (one, two) = (one.unwrap(), two.unwrap());
    let firsts = [&one, &two].map(|made| matches!(made, Made::First(_)));
    assert_ne!(firsts[0], firsts[1]);
    assert_eq!(one.into_record(), two.into_record());

    assert_eq!(stored.ledger.accounts.list(user).await.unwrap().len(), 1);
    assert_eq!(stored.investments.list(user).await.unwrap().len(), 1);
    for (id, kind) in [(account, "account"), (investment, "investment")] {
        let kept = (user.as_uuid(), kind.to_owned(), true, None);
        assert_eq!(stored.claim(id).await, Some(kept));
    }
}

// Archived, refused by its use case and the person at the limit: none of it is asked of a repeat.
#[tokio::test]
async fn a_repeat_of_an_account_answers_it_as_it_is_now_and_other_content_is_taken() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let accounts = &stored.ledger.accounts;
    let id = Uuid::now_v7();
    let sent = || account_attempt(savings(id, 5));
    accounts.create(user, sent(), at(0)).await.unwrap();
    for _ in 1..50 {
        stored.ledger.account(user, 0).await;
    }
    let change = AccountChange {
        name: Name::parse("Viejos").unwrap(),
        institution: Some(Institution::Nequi),
        balance: Some(Balance::new(units(0)).unwrap()),
    };
    let changed = accounts.update(user, AccountId::from_uuid(id), change, at(1));
    let changed = changed.await.unwrap();

    let repeat = accounts.create(user, refused(sent()), at(2)).await;
    assert_eq!(repeat.unwrap(), Made::Repeat(changed.clone()));
    let archive = accounts.archive(user, changed.id, at(2));
    archive.await.unwrap();
    let repeat = accounts.create(user, refused(sent()), at(3)).await;
    assert_eq!(repeat.unwrap(), Made::Repeat(changed));

    let taken = accounts.create(user, account_attempt(savings(id, 6)), at(3));
    assert_eq!(code(&taken.await), Some("RECORD_ID_TAKEN"));
    let taken = accounts.create(other, sent(), at(3)).await;
    assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"));
    assert_eq!(accounts.list(other).await.unwrap(), []);
    assert_eq!(accounts.list(user).await.unwrap().len(), 49);
}

#[tokio::test]
async fn a_repeat_of_an_investment_answers_it_as_it_is_now_and_other_content_is_taken() {
    let stored = Stored::start().await;
    let (person, other) = (stored.person().await, stored.person().await);
    let id = Uuid::now_v7();
    let sent = || investment_attempt(coins(id, "Ethereum"));
    let investments = &stored.investments;
    let first = investments.create(person.user, sent(), at(0)).await;
    let first = first.unwrap().into_record();
    let held = Person {
        coins: first.id,
        ..person
    };
    let bought = stored.record(RecordKind::Movement, held, Uuid::now_v7(), 30);
    let Record::Movement(bought) = bought.await.unwrap().into_record() else {
        panic!("a movement");
    };

    let repeat = investments.create(person.user, refused(sent()), at(2));
    assert_eq!(repeat.await.unwrap(), Made::Repeat(bought.investment));
    let emptied = "UPDATE barras.investments SET quantity = 0, value = 0, archived_at = now() \
                   WHERE id = ANY($1)";
    stored.ledger.run(emptied, &[id]).await;
    let repeat = investments.create(person.user, refused(sent()), at(3));
    let Made::Repeat(archived) = repeat.await.unwrap() else {
        panic!("a repeat");
    };
    assert_eq!((archived.id, archived.value), (first.id, first.value));

    let changed = investment_attempt(coins(id, "Solana"));
    let taken = investments.create(person.user, changed, at(3)).await;
    assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"));
    let taken = investments.create(other.user, sent(), at(3)).await;
    assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"));
    assert_eq!(investments.list(other.user).await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_account_or_an_investment_refused_leaves_no_claim_and_one_with_no_claim_holds_its_id() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let accounts = &stored.ledger.accounts;
    let id = Uuid::now_v7();
    let account = || account_attempt(savings(id, 5));
    let investment = || investment_attempt(coins(id, "BTC"));
    let answer = accounts.create(user, refused(account()), at(0)).await;
    assert_eq!(code(&answer), Some("TRANSACTION_DATE_NOT_VALID"));
    let answer = stored
        .investments
        .create(user, refused(investment()), at(0));
    assert_eq!(code(&answer.await), Some("TRANSACTION_DATE_NOT_VALID"));
    assert_eq!(stored.claim(id).await, None);

    let forget = "DELETE FROM barras.record_claims WHERE id = ANY($1)";
    accounts.create(user, account(), at(0)).await.unwrap();
    stored.ledger.run(forget, &[id]).await;
    let taken = accounts.create(user, account(), at(1)).await;
    assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"));

    let made = stored.investments.create(user, investment(), at(0)).await;
    made.unwrap();
    stored.ledger.run(forget, &[id]).await;
    let taken = stored.investments.create(user, investment(), at(1)).await;
    assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"));
    assert_eq!(stored.claim(id).await, None);
}

// The id of a deleted record of theirs makes no account either.
#[tokio::test]
async fn an_account_or_an_investment_under_the_id_of_a_deleted_record_is_not_opened() {
    let stored = Stored::start().await;
    let (person, other) = (stored.person().await, stored.person().await);
    let id = Uuid::now_v7();
    let kind = RecordKind::Transaction;
    stored.record(kind, person, id, 30).await.unwrap();
    assert_eq!(stored.delete(kind, person, id).await, None);

    for (user, refusal) in [
        (person.user, "RECORD_DELETED"),
        (other.user, "RECORD_ID_TAKEN"),
    ] {
        let account = account_attempt(savings(id, 5));
        let answer = stored.ledger.accounts.create(user, account, at(3)).await;
        assert_eq!(code(&answer), Some(refusal));
        let investment = investment_attempt(coins(id, "BTC"));
        let answer = stored.investments.create(user, investment, at(3)).await;
        assert_eq!(code(&answer), Some(refusal));
    }
}

// As the other kinds: a create waits for the purge with nothing the purge reaches, and the person
// gone, it opens nothing.
#[tokio::test]
async fn a_create_waits_for_who_holds_the_person() {
    let stored = Stored::start().await;
    let person = stored.person().await;
    let purge = Held::person(&stored.ledger, person.user).await;
    let accounts = stored.ledger.accounts.clone();
    let investments = stored.investments.clone();
    let user = person.user;
    let account = account_attempt(savings(Uuid::now_v7(), 5));
    let investment = investment_attempt(coins(Uuid::now_v7(), "BTC"));
    let opening = tokio::spawn(async move { code(&accounts.create(user, account, at(1)).await) });
    let investing =
        tokio::spawn(async move { code(&investments.create(user, investment, at(1)).await) });
    stored.ledger.waiting_for_a_lock(2).await;
    let tables = ["record_claims", "accounts", "investments"];
    purge.purge(user, &tables).await;

    assert_eq!(opening.await.unwrap(), Some("CAPITAL_UNAVAILABLE"));
    assert_eq!(investing.await.unwrap(), Some("CAPITAL_UNAVAILABLE"));
}

#[tokio::test]
async fn a_claim_is_of_a_kind_of_the_catalog_and_kept_or_deleted_never_both() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    for kind in RecordKind::ALL {
        let rest = format!("'{}', sha256('sent'), NULL", kind.code());
        assert_eq!(stored.claimed(user, &rest).await.1, None);
    }
    for (rest, constraint) in [
        ("'budget', sha256('sent'), NULL", "record_claims_kind_check"),
        ("'account', 'sent', NULL", "record_claims_digest_check"),
        (
            "'account', NULL, NULL",
            "record_claims_kept_or_deleted_check",
        ),
        (
            "'account', sha256('sent'), now()",
            "record_claims_kept_or_deleted_check",
        ),
    ] {
        let refusal = stored.claimed(user, rest).await.1;
        assert_eq!(refusal, Some(("23514".to_owned(), constraint.to_owned())));
    }
}
