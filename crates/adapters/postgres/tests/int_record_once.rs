//! A record made once however many times its request arrives (BAR-43 spec §3.16; ADR-0056), against a
//! real Postgres in a container of each test's own, with the locks a test holds so that the tries
//! meet: two at once, one beside a deletion, one whose first try is refused; what each leaves in
//! `barras.record_claims`; the records made with no claim; and the CHECKs of the table.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod ledger;

use barras_adapter_postgres::CapitalTransactionRepository;
use barras_capital::domain::account::AccountId;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::category_choice::{CategoryChoice, DefaultCategory};
use barras_capital::domain::claim::{Made, RecordKind};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::note::Note;
use barras_capital::domain::transaction::{TransactionDetails, TransactionId};
use barras_capital::ports::{AccountStore, TransactionRecorded, TransactionStore};
use barras_capital::testing::transaction_attempt;
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{ExpenseCategory, UserId};
use time::Duration;
use tokio::task::JoinHandle;
use uuid::Uuid;

use ledger::{Held, Ledger, at, code, units};

type Written = Result<Made<TransactionRecorded>, CapitalError>;

const TRANSACTIONS: &str = "SELECT FROM barras.transactions WHERE id = ANY($1) FOR UPDATE";

/// The claims of `$1`: whose, of what kind, whether a digest is kept, and when it was deleted.
const CLAIMS: &str = "SELECT user_id, kind, digest IS NOT NULL, deleted_at \
                      FROM barras.record_claims WHERE id = $1";

type ClaimRow = (Uuid, String, bool, Option<time::OffsetDateTime>);

struct Stored {
    ledger: Ledger,
    transactions: CapitalTransactionRepository,
}

impl Stored {
    async fn start() -> Self {
        let ledger = Ledger::start().await;
        Self {
            transactions: CapitalTransactionRepository::new(&ledger.pools),
            ledger,
        }
    }

    async fn record(
        &self,
        user: UserId,
        id: TransactionId,
        details: TransactionDetails,
    ) -> Written {
        let attempt = transaction_attempt(id, details);
        self.transactions.record(user, attempt, at(1)).await
    }

    /// A try that goes on while the test does.
    fn recording(
        &self,
        user: UserId,
        id: TransactionId,
        details: TransactionDetails,
    ) -> JoinHandle<Written> {
        let transactions = self.transactions.clone();
        let attempt = transaction_attempt(id, details);
        tokio::spawn(async move { transactions.record(user, attempt, at(1)).await })
    }

    fn deleting(&self, user: UserId, id: TransactionId) -> JoinHandle<Option<&'static str>> {
        let transactions = self.transactions.clone();
        tokio::spawn(async move { code(&transactions.delete(user, id, at(2)).await) })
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

#[tokio::test]
async fn two_tries_at_once_record_once_and_the_second_answers_the_first_s_record() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 100).await;
    let id = TransactionId::generate();
    let held = Held::accounts(&stored.ledger, &[account]).await;
    let first = stored.recording(user, id, expense(account, 30));
    stored.ledger.waiting_for_a_lock(1).await;
    let second = stored.recording(user, id, expense(account, 30));
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;

    let (first, second) = (first.await.unwrap(), second.await.unwrap());

    assert!(is_first(&first) && !is_first(&second));
    let (first, second) = (first.unwrap(), second.unwrap());
    assert_eq!(first.into_record(), second.into_record());
    assert_eq!(stored.ledger.balance(account).await, units(70));
    stored.ledger.assert_adds_up().await;
    let claim = stored.claim(id.as_uuid()).await;
    let kept = (user.as_uuid(), "transaction".to_owned(), true, None);
    assert_eq!(claim, Some(kept));
}

#[tokio::test]
async fn a_try_that_waits_for_one_refused_is_the_first() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let [closed, open] = [
        stored.ledger.account(user, 0).await,
        stored.ledger.account(user, 100).await,
    ];
    let id = TransactionId::generate();
    let archived = "UPDATE barras.accounts SET archived_at = now() WHERE id = ANY($1)";
    let held = Held::on(&stored.ledger, archived, &[closed.as_uuid()]).await;
    let refused = stored.recording(user, id, expense(closed, 30));
    stored.ledger.waiting_for_a_lock(1).await;
    let corrected = stored.recording(user, id, expense(open, 30));
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;

    let refused = refused.await.unwrap();
    assert_eq!(code(&refused), Some("ACCOUNT_NOT_FOUND"));
    assert!(is_first(&corrected.await.unwrap()));
    assert_eq!(stored.ledger.balance(open).await, units(70));
}

#[tokio::test]
async fn a_refused_try_leaves_no_claim() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 100).await;
    let id = TransactionId::generate();
    let missing = expense(AccountId::generate(), 30);
    let refused = stored.record(user, id, missing).await;
    assert_eq!(code(&refused), Some("ACCOUNT_NOT_FOUND"));

    let mut judged = transaction_attempt(id, expense(account, 30));
    judged.judged = Err(CapitalError::TransactionDateNotValid);
    let refused = stored.transactions.record(user, judged, at(1)).await;
    assert_eq!(code(&refused), Some("TRANSACTION_DATE_NOT_VALID"));

    assert_eq!(stored.claim(id.as_uuid()).await, None);
    let made = stored.record(user, id, expense(account, 30)).await;
    assert!(is_first(&made));
}

// What refuses a first try is not asked of a repeat: not what its use case judged, nor whether its
// account is archived since. What an edit made of it is what it answers.
#[tokio::test]
async fn a_repeat_answers_the_transaction_as_it_is_now_whatever_would_refuse_a_new_one() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let [from, to] = [
        stored.ledger.account(user, 100).await,
        stored.ledger.account(user, 7).await,
    ];
    let id = TransactionId::generate();
    stored.record(user, id, expense(from, 30)).await.unwrap();
    let edited = stored.transactions.edit(user, id, expense(to, 7), at(2));
    let mut edited = edited.await.unwrap();
    edited.accounts.left = None;
    stored
        .ledger
        .accounts
        .archive(user, to, at(3))
        .await
        .unwrap();

    let mut again = transaction_attempt(id, expense(from, 30));
    again.judged = Err(CapitalError::TransactionDateNotValid);
    let repeat = stored.transactions.record(user, again, at(4)).await;

    assert_eq!(repeat.unwrap(), Made::Repeat(edited));
    assert_eq!(stored.ledger.balance(from).await, units(100));
    assert_eq!(stored.ledger.balance(to).await, units(0));
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn an_id_of_other_content_of_another_person_or_of_another_kind_is_taken() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let account = stored.ledger.account(user, 100).await;
    let theirs = stored.ledger.account(other, 100).await;
    let id = TransactionId::generate();
    stored.record(user, id, expense(account, 30)).await.unwrap();
    let (transfer, refusal) = stored
        .claimed(user, "'transfer', sha256('a transfer'), NULL")
        .await;
    assert_eq!(refusal, None);
    let (deleted, refusal) = stored.claimed(user, "'transfer', NULL, now()").await;
    assert_eq!(refusal, None);

    for (user, id, details) in [
        (user, id, expense(account, 31)),
        (other, id, expense(theirs, 30)),
        (other, id, expense(account, 30)),
        (
            user,
            TransactionId::from_uuid(transfer),
            expense(account, 30),
        ),
        (
            other,
            TransactionId::from_uuid(deleted),
            expense(theirs, 30),
        ),
    ] {
        let taken = stored.record(user, id, details).await;
        assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"));
    }
    assert_eq!(stored.ledger.balance(account).await, units(70));
    assert_eq!(stored.ledger.balance(theirs).await, units(100));
}

#[tokio::test]
async fn a_deleted_transaction_keeps_its_id_and_nothing_of_what_was_sent() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 100).await;
    let id = TransactionId::generate();
    stored.record(user, id, expense(account, 30)).await.unwrap();
    stored.transactions.delete(user, id, at(2)).await.unwrap();

    let claim = stored.claim(id.as_uuid()).await;
    let gone = (user.as_uuid(), "transaction".to_owned(), false, Some(at(2)));
    assert_eq!(claim, Some(gone));
    for amount in [30, 31] {
        let again = stored.record(user, id, expense(account, amount)).await;
        assert_eq!(code(&again), Some("RECORD_DELETED"));
    }
    assert_eq!(stored.ledger.balance(account).await, units(100));
    let again = stored.transactions.delete(user, id, at(3)).await;
    assert_eq!(code(&again), Some("TRANSACTION_NOT_FOUND"));
}

#[tokio::test]
async fn a_repeat_that_meets_a_deletion_answers_deleted() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 100).await;
    let id = TransactionId::generate();
    stored.record(user, id, expense(account, 30)).await.unwrap();
    let held = Held::on(&stored.ledger, TRANSACTIONS, &[id.as_uuid()]).await;
    let deletion = stored.deleting(user, id);
    stored.ledger.waiting_for_a_lock(1).await;
    let repeat = stored.recording(user, id, expense(account, 30));
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;

    assert_eq!(deletion.await.unwrap(), None);
    assert_eq!(code(&repeat.await.unwrap()), Some("RECORD_DELETED"));
    assert_eq!(stored.ledger.balance(account).await, units(100));
}

#[tokio::test]
async fn a_deletion_that_meets_a_repeat_waits_and_the_repeat_answers_the_record() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 100).await;
    let id = TransactionId::generate();
    stored.record(user, id, expense(account, 30)).await.unwrap();
    let held = Held::on(&stored.ledger, TRANSACTIONS, &[id.as_uuid()]).await;
    let repeat = stored.recording(user, id, expense(account, 30));
    stored.ledger.waiting_for_a_lock(1).await;
    let deletion = stored.deleting(user, id);
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;

    assert!(!is_first(&repeat.await.unwrap()));
    assert_eq!(deletion.await.unwrap(), None);
    assert_eq!(stored.ledger.balance(account).await, units(100));
}

// As those made before the table was, and those of a seed.
#[tokio::test]
async fn a_transaction_with_no_claim_holds_its_id_and_its_deletion_claims_it() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let account = stored.ledger.account(user, 100).await;
    let theirs = stored.ledger.account(other, 100).await;
    let id = TransactionId::generate();
    stored.record(user, id, expense(account, 30)).await.unwrap();
    let ids = [id.as_uuid()];
    let forget = "DELETE FROM barras.record_claims WHERE id = ANY($1)";
    stored.ledger.run(forget, &ids).await;

    for (user, account) in [(user, account), (other, theirs)] {
        let taken = stored.record(user, id, expense(account, 30)).await;
        assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"));
    }
    assert_eq!(stored.claim(id.as_uuid()).await, None);
    assert_eq!(stored.ledger.balance(account).await, units(70));
    assert_eq!(stored.ledger.balance(theirs).await, units(100));

    stored.transactions.delete(user, id, at(2)).await.unwrap();
    let again = stored.record(user, id, expense(account, 30)).await;
    assert_eq!(code(&again), Some("RECORD_DELETED"));
}

#[tokio::test]
async fn a_deletion_that_finds_no_transaction_changes_no_claim() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let account = stored.ledger.account(user, 100).await;
    let id = TransactionId::generate();
    stored.record(user, id, expense(account, 30)).await.unwrap();
    let kept = stored.claim(id.as_uuid()).await;
    let (transfer, _) = stored
        .claimed(user, "'transfer', sha256('a transfer'), NULL")
        .await;
    let unknown = TransactionId::generate();
    for (user, id) in [
        (other, id),
        (user, TransactionId::from_uuid(transfer)),
        (user, unknown),
    ] {
        let refused = stored.transactions.delete(user, id, at(2)).await;
        assert_eq!(code(&refused), Some("TRANSACTION_NOT_FOUND"));
    }
    assert_eq!(stored.claim(id.as_uuid()).await, kept);
    let transfer = stored.claim(transfer).await.unwrap();
    assert_eq!((transfer.2, transfer.3), (true, None));
    assert_eq!(stored.claim(unknown.as_uuid()).await, None);
}

#[tokio::test]
async fn a_deletion_clears_the_person_s_claims_deleted_over_91_days_ago_and_no_other() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let account = stored.ledger.account(user, 100).await;
    let id = TransactionId::generate();
    stored.record(user, id, expense(account, 30)).await.unwrap();
    let last_day = at(2) - Duration::days(91);
    let before = last_day - Duration::microseconds(1);
    let mut claims = Vec::new();
    for (user, deleted_at, is_kept) in [
        (user, before, false),
        (user, last_day, true),
        (other, before, true),
    ] {
        let rest = format!("'movement', NULL, '{deleted_at}'");
        let (id, refusal) = stored.claimed(user, &rest).await;
        assert_eq!(refusal, None);
        claims.push((id, is_kept));
    }

    stored.transactions.delete(user, id, at(2)).await.unwrap();

    for (id, is_kept) in claims {
        assert_eq!(stored.claim(id).await.is_some(), is_kept);
    }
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
