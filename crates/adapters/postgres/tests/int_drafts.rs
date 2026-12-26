//! What Barras reads and a person has not confirmed (BAR-43 spec §3.9; BAR-49 plan R2 to R7), against
//! a real Postgres in a container of each test's own: one draft for one source, what closing one
//! leaves, the two that meet on one draft or on one account, the possible duplicate, and the CHECKs
//! of `barras.transaction_drafts`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod ledger;

use std::pin::Pin;
use std::time::Instant;

use barras_adapter_postgres::{CapitalDraftRepository, CapitalTransactionRepository};
use barras_capital::domain::account::AccountId;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::category::CategoryId;
use barras_capital::domain::category_choice::{CategoryChoice, DefaultCategory};
use barras_capital::domain::claim::{Attempt, Made};
use barras_capital::domain::content;
use barras_capital::domain::draft::{
    Draft, DraftId, DraftKey, DraftSource, NewReading, Proposal, ReadKind, ReadParts,
};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::fingerprint::Fingerprint;
use barras_capital::domain::income_category::IncomeCategory;
use barras_capital::domain::merchant::Merchant;
use barras_capital::domain::transaction::{TransactionDetails, TransactionId};
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_capital::ports::{AccountStore, DraftStore, TransactionRecorded, TransactionStore};
use barras_capital::testing::transaction_attempt;
use barras_kernel::fixed_code::FixedCode as _;
use barras_kernel::{Currency, ExpenseCategory, PageLimit, UserId};
use rust_decimal::Decimal;
use time::{Duration, OffsetDateTime};
use tokio::task::JoinHandle;
use uuid::Uuid;

use ledger::{Held, Ledger, at, code, units};

type Confirmed = Result<Made<TransactionRecorded>, CapitalError>;

struct Stored {
    ledger: Ledger,
    drafts: CapitalDraftRepository,
    transactions: CapitalTransactionRepository,
}

fn amount(units: i64) -> Amount {
    Amount::new(Decimal::from(units)).unwrap()
}

fn expense(account: AccountId, units: i64, occurred_at: OffsetDateTime) -> TransactionDetails {
    let category = DefaultCategory::read(TransactionKind::Expense, "groceries").unwrap();
    TransactionDetails {
        account,
        amount: amount(units),
        category: CategoryChoice::Default(category),
        occurred_at,
        note: None,
    }
}

/// An expense of 7 pesos at the fixed time.
fn purchase() -> ReadParts {
    ReadParts {
        kind: Some(ReadKind::Kind(TransactionKind::Expense)),
        amount: Some(amount(7)),
        currency: Some(Currency::COP),
        occurred_at: Some(at(0)),
        merchant: Some(Merchant::parse("Tienda").unwrap()),
    }
}

/// The source that is told from the others by `text`.
fn reading(text: &str, parts: Option<ReadParts>) -> NewReading {
    let mut fingerprint = [0; 32];
    fingerprint[..text.len()].copy_from_slice(text.as_bytes());
    NewReading {
        id: DraftId::generate(),
        source: DraftSource::Receipt,
        fingerprint: Fingerprint::from_bytes(fingerprint),
        account: None,
        parts,
    }
}

/// A code the CHECK of the table lacks would refuse every reading in that category.
#[tokio::test]
async fn a_draft_in_each_category_of_the_catalogs_is_kept_and_read_back() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let income = IncomeCategory::ALL.iter().copied();
    let expense = ExpenseCategory::ALL.iter().copied();
    let every = income
        .map(DefaultCategory::Income)
        .chain(expense.map(DefaultCategory::Expense));

    for category in every {
        let kind = Some(ReadKind::Category(CategoryChoice::Default(category)));
        let parts = ReadParts { kind, ..purchase() };
        let text = format!("{:?} {}", category.kind(), category.code());
        let kept = stored.keep(user, reading(&text, Some(parts))).await;

        let found = stored.drafts.find(user, kept.id).await.unwrap();
        assert_eq!(found.proposal.unwrap().parts.kind, kind, "{text}");
    }
}

impl Stored {
    async fn start() -> Self {
        let ledger = Ledger::start().await;
        Self {
            drafts: CapitalDraftRepository::new(&ledger.pools),
            transactions: CapitalTransactionRepository::new(&ledger.pools),
            ledger,
        }
    }

    async fn keep(&self, user: UserId, reading: NewReading) -> Draft {
        let made = self.drafts.keep(user, reading, at(0)).await.unwrap();
        assert!(matches!(made, Made::First(_)), "a draft waited already");
        made.into_record()
    }

    /// A draft of the source `text` in no account.
    async fn draft(&self, user: UserId, text: &str) -> DraftId {
        self.keep(user, reading(text, Some(purchase()))).await.id
    }

    async fn ready(&self, user: UserId) -> Vec<Draft> {
        let page = self.drafts.list(user, PageLimit::DEFAULT, None).await;
        page.unwrap().items
    }

    fn confirming(
        &self,
        user: UserId,
        draft: DraftId,
        id: TransactionId,
        details: TransactionDetails,
    ) -> Pin<Box<dyn Future<Output = Confirmed> + Send>> {
        let drafts = self.drafts.clone();
        Box::pin(async move {
            let attempt = Attempt {
                id,
                sent: content::of_confirmation(draft, &details),
                judged: Ok(details),
            };
            drafts.confirm(user, draft, attempt, at(1)).await
        })
    }

    /// Confirms the draft under an id of its own, and answers the transaction's.
    async fn confirmed(
        &self,
        user: UserId,
        draft: DraftId,
        details: TransactionDetails,
    ) -> TransactionId {
        let id = TransactionId::generate();
        self.confirming(user, draft, id, details).await.unwrap();
        id
    }

    async fn spend(
        &self,
        user: UserId,
        account: AccountId,
        units: i64,
        occurred_at: OffsetDateTime,
    ) -> TransactionId {
        let id = TransactionId::generate();
        let attempt = transaction_attempt(id, expense(account, units, occurred_at));
        self.transactions
            .record(user, attempt, at(0))
            .await
            .unwrap();
        id
    }

    fn deleting(&self, user: UserId, id: TransactionId) -> JoinHandle<Option<&'static str>> {
        let transactions = self.transactions.clone();
        tokio::spawn(async move { code(&transactions.delete(user, id, at(2)).await) })
    }

    /// The state of the draft as stored, the transaction it became, and how many of its columns
    /// still hold what was read.
    async fn row(&self, id: DraftId) -> (String, Option<Uuid>, i32) {
        sqlx::query_as(
            "SELECT state, transaction_id, \
                    num_nonnulls(account_id, kind, amount, currency, occurred_at, merchant, \
                                 category_code, category_id) \
             FROM barras.transaction_drafts WHERE id = $1",
        )
        .bind(id.as_uuid())
        .fetch_one(&mut self.ledger.connect().await)
        .await
        .unwrap()
    }

    async fn count(&self, table: &str) -> i64 {
        let count = format!("SELECT count(*) FROM barras.{table}");
        sqlx::query_scalar(sqlx::AssertSqlSafe(count))
            .fetch_one(&mut self.ledger.connect().await)
            .await
            .unwrap()
    }

    /// Gives the person `count` more drafts of `state`, read at `read_at`.
    async fn fill(&self, user: UserId, state: &str, count: i64, read_at: OffsetDateTime) {
        sqlx::query(
            "INSERT INTO barras.transaction_drafts \
                 (id, user_id, source, state, fingerprint, closed_at, created_at) \
             SELECT uuidv7(), $1, 'receipt', $2, sha256(convert_to($2 || n, 'UTF8')), \
                    CASE WHEN $2 <> 'ready' THEN $4 END, $4 \
             FROM generate_series(1, $3) AS n",
        )
        .bind(user.as_uuid())
        .bind(state)
        .bind(count)
        .bind(read_at)
        .execute(&mut self.ledger.connect().await)
        .await
        .unwrap();
    }
}

async fn held(stored: &Stored, draft: DraftId) -> Held {
    let statement = "SELECT FROM barras.transaction_drafts WHERE id = ANY($1) FOR UPDATE";
    Held::on(&stored.ledger, statement, &[draft.as_uuid()]).await
}

#[tokio::test]
async fn a_reading_is_read_back_whole_and_counts_nowhere() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 50).await;
    let category = CategoryId::generate();
    let own = "INSERT INTO barras.categories (id, user_id, kind, name, created_at, updated_at) \
               SELECT $1[1], $1[2], 'expense', 'Mascotas', now(), now()";
    let ids = [category.as_uuid(), user.as_uuid()];
    stored
        .ledger
        .run(&own.replace("$1", "($1::uuid[])"), &ids)
        .await;

    let mut whole = reading("whole", Some(purchase()));
    whole.account = Some(account);
    whole.parts.as_mut().unwrap().kind = Some(ReadKind::Category(CategoryChoice::Own {
        id: category,
        kind: TransactionKind::Expense,
    }));
    let bare = reading("bare", Some(ReadParts::default()));
    let unreadable = reading("unreadable", None);
    let mut expected = Vec::new();
    for reading in [whole, bare, unreadable] {
        let kept = Draft {
            id: reading.id,
            source: reading.source,
            proposal: reading.parts.clone().map(|parts| Proposal {
                account: reading.account,
                parts,
                possible_duplicate: None,
            }),
            created_at: at(0),
        };
        assert_eq!(stored.keep(user, reading).await, kept);
        assert_eq!(stored.drafts.find(user, kept.id).await.unwrap(), kept);
        expected.push(kept);
    }

    expected.pop();
    expected.reverse();
    assert_eq!(stored.ready(user).await, expected);
    let one = PageLimit::new(1).unwrap();
    let first = stored.drafts.list(user, one, None).await.unwrap();
    assert_eq!(first.items, expected[..1]);
    let after = DraftKey::decode(first.next.unwrap().as_str()).unwrap();
    let last = stored.drafts.list(user, one, Some(after)).await.unwrap();
    assert_eq!((last.items.as_slice(), last.next), (&expected[1..], None));
    assert_eq!(stored.ledger.balance(account).await, units(50));
    assert_eq!(stored.count("transactions").await, 0);
}

#[tokio::test]
async fn a_source_is_read_again_on_its_row_unless_it_waits_or_was_recorded() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 50).await;
    let first = stored.keep(user, reading("one", None)).await.id;
    let again = async |minutes| {
        let read = reading("one", Some(purchase()));
        stored.drafts.keep(user, read, at(minutes)).await
    };

    let draft = again(1).await.unwrap();
    let Made::First(draft) = draft else {
        panic!("an unreadable draft waited");
    };
    assert_eq!((draft.id, draft.created_at), (first, at(1)));
    assert_eq!(again(2).await.unwrap(), Made::Repeat(draft));

    stored.drafts.discard(user, first, at(3)).await.unwrap();
    assert_eq!(stored.row(first).await, ("discarded".into(), None, 0));
    let gone = stored.drafts.discard(user, first, at(3)).await;
    assert_eq!(code(&gone), Some("DRAFT_NOT_FOUND"));
    assert_eq!(again(4).await.unwrap().into_record().id, first);

    let details = expense(account, 7, at(0));
    let transaction = stored.confirmed(user, first, details).await;
    let became = Some(transaction.as_uuid());
    assert_eq!(stored.row(first).await, ("confirmed".into(), became, 0));
    assert_eq!(
        code(&stored.drafts.find(user, first).await),
        Some("DRAFT_NOT_FOUND")
    );
    assert_eq!(code(&again(5).await), Some("RECEIPT_ALREADY_RECORDED"));

    assert_eq!(stored.deleting(user, transaction).await.unwrap(), None);
    assert_eq!(stored.row(first).await, ("confirmed".into(), None, 0));
    assert_eq!(again(6).await.unwrap().into_record().id, first);
    assert_eq!(stored.count("transaction_drafts").await, 1);
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn what_a_draft_may_not_name_is_not_found_and_nothing_is_kept() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let theirs = stored.ledger.account(other, 0).await;
    let archived = stored.ledger.account(user, 0).await;
    stored
        .ledger
        .accounts
        .archive(user, archived, at(1))
        .await
        .unwrap();

    for account in [theirs, archived, AccountId::generate()] {
        for parts in [Some(purchase()), None] {
            let mut read = reading("one", parts);
            read.account = Some(account);
            let refused = stored.drafts.keep(user, read, at(2)).await;
            assert_eq!(code(&refused), Some("ACCOUNT_NOT_FOUND"));
        }
    }
    let mut parts = purchase();
    parts.kind = Some(ReadKind::Category(CategoryChoice::Own {
        id: CategoryId::generate(),
        kind: TransactionKind::Expense,
    }));
    let refused = stored
        .drafts
        .keep(user, reading("one", Some(parts)), at(2))
        .await;
    assert_eq!(code(&refused), Some("CATEGORY_NOT_FOUND"));
    assert_eq!(stored.count("transaction_drafts").await, 0);
}

#[tokio::test]
async fn only_a_source_never_read_meets_the_limits() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let old = stored.draft(user, "old").await;
    stored.drafts.discard(user, old, at(0)).await.unwrap();
    stored.fill(user, "ready", 99, at(0)).await;
    let last = stored.draft(user, "last").await;
    let refused = async |user, text| {
        let kept = stored
            .drafts
            .keep(user, reading(text, Some(purchase())), at(1))
            .await;
        code(&kept)
    };

    let limit = Some("DRAFT_LIMIT_REACHED");
    assert_eq!(refused(user, "more").await, limit);
    assert_eq!(refused(user, "last").await, None);
    assert_eq!(refused(user, "old").await, None);
    assert_eq!(refused(other, "more").await, None);

    // 101 of them are the person's by now, whom 100,000 closed ones stop too.
    stored.drafts.discard(user, last, at(1)).await.unwrap();
    let all = "UPDATE barras.transaction_drafts SET state = 'expired', closed_at = now(), \
                   kind = NULL, amount = NULL, currency = NULL, occurred_at = NULL, \
                   merchant = NULL WHERE user_id = ANY($1)";
    stored.ledger.run(all, &[user.as_uuid()]).await;
    stored.fill(user, "discarded", 99_898, at(0)).await;
    assert_eq!(refused(user, "the 100,000th").await, None);
    assert_eq!(refused(user, "more").await, limit);
    assert_eq!(refused(user, "last").await, None);
}

#[tokio::test]
async fn a_confirmation_refused_leaves_the_draft_open_and_no_claim() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let account = stored.ledger.account(user, 0).await;
    let theirs = stored.ledger.account(other, 0).await;
    let draft = stored.draft(user, "one").await;
    let id = TransactionId::generate();

    let details = expense(theirs, 7, at(0));
    let refused = stored.confirming(user, draft, id, details).await;
    assert_eq!(code(&refused), Some("ACCOUNT_NOT_FOUND"));
    let details = expense(theirs, 7, at(0));
    let stranger = stored.confirming(other, draft, id, details).await;
    assert_eq!(code(&stranger), Some("DRAFT_NOT_FOUND"));
    assert_eq!(stored.count("record_claims").await, 2); // the accounts' own
    assert_eq!(stored.row(draft).await.0, "ready");

    let details = expense(account, 7, at(0));
    let made = stored.confirming(user, draft, id, details.clone()).await;
    let made = made.unwrap();
    assert!(matches!(made, Made::First(_)), "{made:?}");
    let repeat = stored.confirming(user, draft, id, details.clone()).await;
    assert_eq!(repeat.unwrap(), Made::Repeat(made.into_record()));

    let second = stored.draft(user, "two").await;
    let taken = stored.confirming(user, second, id, details).await;
    assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"));
    assert_eq!(stored.row(second).await.0, "ready");
    assert_eq!(stored.ledger.balance(account).await, units(-7));
}

#[tokio::test]
async fn two_confirmations_at_once_record_one_transaction() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 0).await;
    let id = TransactionId::generate();
    // Under one id the second is a repeat, and under two it finds the draft closed.
    for (text, other, answer) in [
        ("one", id, None),
        ("two", TransactionId::generate(), Some("DRAFT_NOT_FOUND")),
    ] {
        let first = if other == id {
            id
        } else {
            TransactionId::generate()
        };
        let draft = stored.draft(user, text).await;
        let holds = Held::accounts(&stored.ledger, &[account]).await;
        let details = || expense(account, 7, at(0));
        let one = tokio::spawn(stored.confirming(user, draft, first, details()));
        stored.ledger.waiting_for_a_lock(1).await;
        let two = tokio::spawn(stored.confirming(user, draft, other, details()));
        stored.ledger.waiting_for_a_lock(2).await;
        holds.release().await;
        assert!(matches!(one.await.unwrap(), Ok(Made::First(_))));
        assert_eq!(code(&two.await.unwrap()), answer);
    }
    assert_eq!(stored.count("transactions").await, 2);
    assert_eq!(stored.ledger.balance(account).await, units(-14));
}

#[tokio::test]
async fn one_source_read_twice_at_once_is_one_draft() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    // Uncommitted, a draft of the same source makes both wait: the first at the insert, with the
    // lock of the readings, and the second at that lock.
    let mut blocks = Held::person(&stored.ledger, stored.ledger.user().await).await;
    let mut fingerprint = String::from("6f6e65"); // "one"
    fingerprint.push_str(&"00".repeat(29));
    let rival = format!(
        "INSERT INTO barras.transaction_drafts \
             (id, user_id, source, state, fingerprint, created_at) \
         SELECT uuidv7(), id, 'receipt', 'ready', '\\x{fingerprint}', now() FROM unnest($1) AS id"
    );
    blocks.run(&rival, &[user.as_uuid()]).await;
    let keeping = || {
        let drafts = stored.drafts.clone();
        tokio::spawn(async move {
            let read = reading("one", Some(purchase()));
            drafts.keep(user, read, at(0)).await.unwrap()
        })
    };
    let one = keeping();
    stored.ledger.waiting_for_a_lock(1).await;
    let two = keeping();
    stored.ledger.waiting_for_a_lock(2).await;
    let undo = "DELETE FROM barras.transaction_drafts WHERE user_id = ANY($1)";
    blocks.run(undo, &[user.as_uuid()]).await;
    blocks.release().await;

    let Made::First(first) = one.await.unwrap() else {
        panic!("the first is a repeat");
    };
    assert_eq!(two.await.unwrap(), Made::Repeat(first));
    assert_eq!(stored.count("transaction_drafts").await, 1);
}

#[tokio::test]
async fn a_deletion_that_waits_for_its_draft_stops_no_confirmation_for_good() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 0).await;
    let details = || expense(account, 7, at(0));
    let closed = stored.draft(user, "closed").await;
    let transaction = stored.confirmed(user, closed, details()).await;
    let open = stored.draft(user, "open").await;

    // The deletion holds the account and waits for its draft; the other two wait for the account
    // and for that same draft.
    let holds = held(&stored, closed).await;
    let deletion = stored.deleting(user, transaction);
    stored.ledger.waiting_for_a_lock(1).await;
    let id = TransactionId::generate();
    let confirmation = tokio::spawn(stored.confirming(user, open, id, details()));
    stored.ledger.waiting_for_a_lock(2).await;
    let drafts = stored.drafts.clone();
    let reading = tokio::spawn(async move {
        let mut read = reading("closed", Some(purchase()));
        read.account = Some(account);
        drafts.keep(user, read, at(3)).await
    });
    stored.ledger.waiting_for_a_lock(3).await;
    holds.release().await;

    assert_eq!(deletion.await.unwrap(), None);
    assert_eq!(code(&confirmation.await.unwrap()), None);
    // The transaction went while it waited, so its source is read anew.
    assert_eq!(reading.await.unwrap().unwrap().into_record().id, closed);
    assert_eq!(stored.ledger.balance(account).await, units(-7));
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_draft_closed_while_another_step_waits_for_it_is_not_found_by_that_step() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 0).await;
    let draft = stored.draft(user, "one").await;
    let mut holds = held(&stored, draft).await;
    let id = TransactionId::generate();
    let details = expense(account, 7, at(0));
    let confirmation = tokio::spawn(stored.confirming(user, draft, id, details));
    stored.ledger.waiting_for_a_lock(1).await;
    let drafts = stored.drafts.clone();
    let discard = tokio::spawn(async move { drafts.discard(user, draft, at(1)).await });
    stored.ledger.waiting_for_a_lock(2).await;

    // The job passes over a draft that is held, and waits for no one.
    let later = at(0) + Duration::days(40);
    assert_eq!(stored.drafts.expire(later, later).await.unwrap(), 0);
    let expired = "UPDATE barras.transaction_drafts \
                   SET state = 'expired', closed_at = now(), kind = NULL, amount = NULL, \
                       currency = NULL, occurred_at = NULL, merchant = NULL WHERE id = ANY($1)";
    holds.run(expired, &[draft.as_uuid()]).await;
    holds.release().await;

    let not_found = Some("DRAFT_NOT_FOUND");
    assert_eq!(code(&confirmation.await.unwrap()), not_found);
    assert_eq!(code(&discard.await.unwrap()), not_found);
    assert_eq!(stored.count("transactions").await, 0);
    assert_eq!(stored.count("record_claims").await, 1); // the account's own
}

#[tokio::test]
async fn every_write_waits_for_who_holds_the_person_with_nothing_the_purge_reaches() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 0).await;
    let draft = stored.draft(user, "one").await;
    let purge = Held::person(&stored.ledger, user).await;

    let id = TransactionId::generate();
    let details = expense(account, 7, at(0));
    let confirmation = tokio::spawn(stored.confirming(user, draft, id, details));
    let drafts = stored.drafts.clone();
    let discard = tokio::spawn(async move { drafts.discard(user, draft, at(1)).await });
    let drafts = stored.drafts.clone();
    let read = reading("two", Some(purchase()));
    let keeping = tokio::spawn(async move { drafts.keep(user, read, at(1)).await });
    stored.ledger.waiting_for_a_lock(3).await;
    purge.purge(user, &["transaction_drafts", "accounts"]).await;

    assert_eq!(code(&confirmation.await.unwrap()), Some("DRAFT_NOT_FOUND"));
    assert_eq!(code(&discard.await.unwrap()), Some("DRAFT_NOT_FOUND"));
    assert_eq!(code(&keeping.await.unwrap()), Some("CAPITAL_UNAVAILABLE"));
    assert_eq!(stored.count("transaction_drafts").await, 0);
}

#[tokio::test]
async fn the_job_erases_the_ready_drafts_of_before_a_thousand_at_a_time() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let old = stored.draft(user, "old").await;
    let unreadable = stored.keep(user, reading("unreadable", None)).await.id;
    stored.fill(other, "ready", 1_000, at(1)).await;
    stored.fill(user, "ready", 1, at(2)).await;

    let (before, now) = (at(2), at(9));
    assert_eq!(stored.drafts.expire(before, now).await.unwrap(), 1_000);
    // The oldest went first.
    assert_eq!(stored.row(old).await, ("expired".into(), None, 0));
    assert_eq!(stored.drafts.expire(before, now).await.unwrap(), 1);
    assert_eq!(stored.drafts.expire(before, now).await.unwrap(), 0);
    assert_eq!(stored.row(unreadable).await.0, "unreadable");
    assert_eq!(stored.ready(user).await.len(), 1);
}

#[tokio::test]
async fn the_possible_duplicate_is_the_closest_of_the_same_money_within_3_days() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let account = stored.ledger.account(user, 0).await;
    let second = stored.ledger.account(user, 0).await;
    let dollars = stored.ledger.account_in(user, Currency::USD, 0).await;
    let theirs = stored.ledger.account(other, 0).await;
    stored.draft(user, "any").await;
    let mut picked = reading("picked", Some(purchase()));
    picked.account = Some(account);
    let picked = stored.keep(user, picked).await.id;
    let duplicates = async || {
        let mut found = [None, None];
        for draft in stored.ready(user).await {
            let index = usize::from(draft.id == picked);
            let single = stored.drafts.find(user, draft.id).await.unwrap();
            assert_eq!(single, draft);
            let proposal = draft.proposal.unwrap();
            found[index] = proposal.possible_duplicate.map(|alike| {
                assert_eq!(alike.currency, Currency::COP);
                alike.id
            });
        }
        found
    };
    let (days, instant) = (Duration::days(3), Duration::microseconds(1));

    stored.spend(user, account, 8, at(0)).await;
    stored.spend(user, dollars, 7, at(0)).await;
    stored.spend(other, theirs, 7, at(0)).await;
    stored.spend(user, account, 7, at(0) - days - instant).await;
    stored.spend(user, account, 7, at(0) + days + instant).await;
    assert_eq!(duplicates().await, [None, None]);

    let edge = stored.spend(user, account, 7, at(0) + days).await;
    assert_eq!(duplicates().await, [Some(edge), Some(edge)]);
    let closer = stored.spend(user, second, 7, at(-60)).await;
    assert_eq!(duplicates().await, [Some(closer), Some(edge)]);
    let tied = stored.spend(user, second, 7, at(60)).await;
    assert_eq!(duplicates().await, [Some(closer.min(tied)), Some(edge)]);

    // One that a repetition recorded says so here too.
    let repeats = "UPDATE barras.transactions SET repeated = true WHERE id = ANY($1)";
    stored.ledger.run(repeats, &[edge.as_uuid()]).await;
    let draft = stored.drafts.find(user, picked).await.unwrap();
    let alike = draft.proposal.unwrap().possible_duplicate.unwrap();
    assert_eq!((alike.id, alike.is_repeated), (edge, true));
}

/// Gives the account `$1` 100,000 expenses, each `$2` before the one after it.
fn crowd(apart: &str) -> String {
    format!(
        "INSERT INTO barras.transactions \
             (id, user_id, account_id, kind, amount, category_code, occurred_at, \
              created_at, updated_at) \
         SELECT uuidv7(), a.user_id, a.id, 'expense', 1 + n % 50, 'groceries', \
                now() - n * interval '{apart}', now(), now() \
         FROM barras.accounts a, generate_series(1, 100000) AS n WHERE a.id = ANY($1)"
    )
}

/// Gives the person `$1` 100 drafts that wait, each dated `apart` before the one after it.
fn waiting(apart: &str) -> String {
    format!(
        "INSERT INTO barras.transaction_drafts \
             (id, user_id, source, state, fingerprint, kind, amount, currency, \
              occurred_at, created_at) \
         SELECT uuidv7(), id, 'receipt', 'ready', sha256(convert_to('' || n, 'UTF8')), \
                'expense', 1 + n % 50, 'COP', now() - n * interval '{apart}', now() \
         FROM unnest($1) AS id, generate_series(1, 100) AS n"
    )
}

/// The largest page of the person's drafts, the quickest of 3 readings: a busy machine slows one, a
/// slow query slows them all.
async fn largest_page(stored: &Stored, user: UserId) -> (Vec<Draft>, std::time::Duration) {
    let mut quickest = std::time::Duration::MAX;
    let mut items = Vec::new();
    for _ in 0..3 {
        let started = Instant::now();
        let page = stored.drafts.list(user, PageLimit::LARGEST, None).await;
        quickest = quickest.min(started.elapsed());
        items = page.unwrap().items;
    }
    assert_eq!(items.len(), 50);
    (items, quickest)
}

// The most drafts that wait, over the most transactions, whose dates span two years.
#[tokio::test]
async fn the_largest_page_of_drafts_over_100000_transactions_is_read_at_once() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 0).await;
    let spent = crowd("10 minutes");
    stored.ledger.run(&spent, &[account.as_uuid()]).await;
    stored
        .ledger
        .run(&waiting("5 days"), &[user.as_uuid()])
        .await;
    stored.ledger.run("ANALYZE", &[]).await;

    let (page, took) = largest_page(&stored, user).await;
    println!("read in {took:?}");
    for draft in page {
        assert!(draft.proposal.unwrap().possible_duplicate.is_some());
    }
    assert!(took.as_millis() < 100, "{took:?}");
}

// All the transactions in the 6 days of every draft, beside the most drafts a person can hold.
#[tokio::test]
async fn the_largest_page_of_drafts_with_100000_transactions_in_their_days_is_read_at_once() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 0).await;
    let spent = crowd("2 seconds");
    stored.ledger.run(&spent, &[account.as_uuid()]).await;
    let ready = waiting("1 second");
    stored.ledger.run(&ready, &[user.as_uuid()]).await;
    stored.fill(user, "discarded", 99_900, at(0)).await;
    stored.ledger.run("ANALYZE", &[]).await;

    let (page, took) = largest_page(&stored, user).await;
    println!("read in {took:?}");
    for draft in page {
        assert!(draft.proposal.unwrap().possible_duplicate.is_some());
    }
    assert!(took.as_millis() < 100, "{took:?}");
}

#[tokio::test]
async fn a_possible_duplicate_is_sought_among_the_1000_newest_of_its_days() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 0).await;
    let dollars = stored.ledger.account_in(user, Currency::USD, 0).await;
    let alike = stored.spend(user, account, 7, at(0)).await;
    let draft = stored
        .keep(user, reading("crowded", Some(purchase())))
        .await
        .id;
    let found = async || {
        let draft = stored.drafts.find(user, draft).await.unwrap();
        let alike = draft.proposal.unwrap().possible_duplicate;
        alike.map(|alike| alike.id)
    };
    // Of another amount and another currency: they count before either is compared.
    let newer = "INSERT INTO barras.transactions \
                     (id, user_id, account_id, kind, amount, category_code, occurred_at, \
                      created_at, updated_at) \
                 SELECT uuidv7(), t.user_id, a.id, 'expense', 8, 'groceries', \
                        t.occurred_at + n * interval '1 second', now(), now() \
                 FROM barras.transactions t, barras.accounts a, generate_series(1, 999) AS n \
                 WHERE t.id = $1[1] AND a.id = $1[2]";
    let ids = [alike.as_uuid(), dollars.as_uuid()];
    stored.ledger.run(newer, &ids).await;
    assert_eq!(found().await, Some(alike));
    stored.spend(user, account, 8, at(1_000)).await;
    assert_eq!(found().await, None);
}

#[tokio::test]
async fn a_row_holds_what_was_read_only_while_it_waits() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let theirs = stored.ledger.account(other, 0).await.as_uuid();
    let refusal = async |state: &str, columns: &str, values: &str| {
        let statement = format!(
            "INSERT INTO barras.transaction_drafts \
                 (id, user_id, source, state, fingerprint, created_at{columns}) \
             VALUES (uuidv7(), '{}', 'receipt', '{state}', sha256(uuidv7()::text::bytea), \
                     now(){values})",
            user.as_uuid(),
        );
        stored.ledger.refusal(statement).await
    };
    let check = |name: &str| {
        Some((
            "23514".to_owned(),
            format!("transaction_drafts_{name}_check"),
        ))
    };

    for state in ["confirmed", "discarded", "expired"] {
        let read = refusal(state, ", closed_at, merchant", ", now(), 'Tienda'").await;
        assert_eq!(read, check("only_ready_holds"), "{state}");
        assert_eq!(refusal(state, "", "").await, check("closed"), "{state}");
        assert_eq!(refusal(state, ", closed_at", ", now()").await, None);
    }
    let unreadable = refusal("unreadable", ", amount", ", 7").await;
    assert_eq!(unreadable, check("only_ready_holds"));
    let closed = refusal("ready", ", closed_at", ", now()").await;
    assert_eq!(closed, check("closed"));
    let both = refusal(
        "ready",
        ", kind, category_code, category_id",
        ", 'expense', 'groceries', uuidv7()",
    );
    assert_eq!(both.await, check("one_category"));
    let without_kind = refusal("ready", ", category_code", ", 'groceries'").await;
    assert_eq!(without_kind, check("category_fits_kind"));
    let account = refusal("ready", ", account_id", &format!(", '{theirs}'")).await;
    assert_eq!(account.unwrap().0, "23503");
    let merchant = refusal("ready", ", merchant", ", ' Tienda'").await;
    assert_eq!(merchant, check("merchant"));
}
