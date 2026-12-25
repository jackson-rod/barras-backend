//! The money a person moves between their accounts, against a real Postgres in a container of each
//! test's own: each write kept with both balances; transfers that cross between two accounts, one
//! beside an expense, two deletions of one, and writes beside an archive and beside the purge, each
//! made to wait for the other, after which every balance is still its opening one and all that moved
//! it; the bounds; the list, by account and a page at a time; what is another person's found by
//! none; the CHECKs; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod ledger;

use std::num::NonZeroU32;

use barras_adapter_postgres::{
    CapitalTransactionRepository, CapitalTransferRepository, DatabaseUrl, Pools,
};
use barras_capital::domain::account::AccountId;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::category_choice::{CategoryChoice, DefaultCategory};
use barras_capital::domain::claim::Made;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::note::Note;
use barras_capital::domain::transaction::{TransactionDetails, TransactionId};
use barras_capital::domain::transfer::{
    NewTransfer, Transfer, TransferAccounts, TransferId, TransferKey, TransferSides, Transferred,
};
use barras_capital::ports::{AccountStore, TransactionStore, TransferStore};
use barras_capital::testing::{transaction_attempt, transfer_attempt};
use barras_kernel::{Currency, ExpenseCategory, PageLimit, UserId};
use barras_testkit::closed_port;
use rust_decimal::Decimal;
use tokio::task::JoinHandle;

use ledger::{Held, Ledger, at, code, units};

fn between(from: AccountId, to: AccountId, sent: i64) -> NewTransfer {
    NewTransfer {
        accounts: TransferAccounts::new(from, to).unwrap(),
        sent: Amount::new(units(sent)).unwrap(),
        received: None,
        occurred_at: at(0),
        note: None,
    }
}

struct Stored {
    ledger: Ledger,
    transfers: CapitalTransferRepository,
}

impl Stored {
    async fn start() -> Self {
        let ledger = Ledger::start().await;
        Self {
            transfers: CapitalTransferRepository::new(&ledger.pools),
            ledger,
        }
    }

    async fn record(&self, user: UserId, new: NewTransfer) -> Result<Transferred, CapitalError> {
        let id = TransferId::generate();
        self.transfers
            .record(user, transfer_attempt(id, new), at(1))
            .await
            .map(Made::into_record)
    }

    async fn add(&self, user: UserId, new: NewTransfer) -> Transfer {
        self.record(user, new).await.unwrap().transfer
    }

    /// A write that goes on while the test does.
    fn recording(
        &self,
        user: UserId,
        new: NewTransfer,
    ) -> JoinHandle<Result<Transferred, CapitalError>> {
        let transfers = self.transfers.clone();
        let id = TransferId::generate();
        tokio::spawn(async move {
            transfers
                .record(user, transfer_attempt(id, new), at(2))
                .await
                .map(Made::into_record)
        })
    }

    fn deleting(
        &self,
        user: UserId,
        id: TransferId,
    ) -> JoinHandle<Result<TransferSides, CapitalError>> {
        let transfers = self.transfers.clone();
        tokio::spawn(async move { transfers.delete(user, id, at(2)).await })
    }

    async fn list(&self, user: UserId, account: Option<AccountId>) -> Vec<Transfer> {
        let limit = PageLimit::new(50).unwrap();
        let page = self.transfers.list(user, account, limit, None).await;
        page.unwrap().items
    }

    /// The balances of the two accounts, as stored.
    async fn both(&self, one: AccountId, other: AccountId) -> [Decimal; 2] {
        [
            self.ledger.balance(one).await,
            self.ledger.balance(other).await,
        ]
    }
}

#[tokio::test]
async fn each_write_is_kept_with_the_balances_of_both_accounts() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let pesos = stored.ledger.account(user, 1_000).await;
    let dollars = stored.ledger.account_in(user, Currency::USD, 5).await;

    let new = NewTransfer {
        received: Some(Amount::new(Decimal::new(25, 2)).unwrap()),
        note: Some(Note::parse("Dólares").unwrap()),
        ..between(pesos, dollars, 1_500)
    };
    let done = stored.record(user, new).await.unwrap();

    assert_eq!(done.sides.from.balance.amount(), units(-500));
    assert_eq!(done.sides.to.balance.amount(), Decimal::new(525, 2));
    let transfer = done.transfer;
    assert_eq!(
        (transfer.sent_currency, transfer.received_currency),
        (Currency::COP, Currency::USD)
    );
    assert_eq!(transfer.note.as_ref().unwrap().as_str(), "Dólares");
    let listed = stored.ledger.accounts.list(user).await.unwrap();
    assert_eq!(listed, [done.sides.from, done.sides.to]);
    assert_eq!(
        stored.list(user, None).await,
        std::slice::from_ref(&transfer)
    );
    let opening = stored.ledger.balances(pesos).await;
    assert_eq!(opening, (Some(units(1_000)), units(-500)));
    stored.ledger.assert_adds_up().await;

    let sides = stored.transfers.delete(user, transfer.id, at(3)).await;
    let sides = sides.unwrap();
    assert_eq!((sides.from.id, sides.to.id), (pesos, dollars));
    assert_eq!(stored.both(pesos, dollars).await, [units(1_000), units(5)]);
    assert_eq!(stored.list(user, None).await, []);
    let again = stored.transfers.delete(user, transfer.id, at(4)).await;
    assert_eq!(code(&again), Some("TRANSFER_NOT_FOUND"));
}

#[tokio::test]
async fn transfers_that_cross_between_two_accounts_never_wait_in_a_circle() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let one = stored.ledger.account(user, 100).await;
    let two = stored.ledger.account(user, 100).await;

    // Held both, so that each waits at the first account it takes: had each taken the one it leaves
    // first, both would get one, then wait for the other's.
    let held = Held::accounts(&stored.ledger, &[one, two]).await;
    let there = stored.recording(user, between(one, two, 10));
    let back = stored.recording(user, between(two, one, 30));
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;

    assert_eq!(code(&there.await.unwrap()), None);
    assert_eq!(code(&back.await.unwrap()), None);
    assert_eq!(stored.both(one, two).await, [units(120), units(80)]);
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_transfer_beside_an_expense_of_its_account_keeps_both() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let one = stored.ledger.account(user, 100).await;
    let two = stored.ledger.account(user, 0).await;
    let expense = TransactionDetails {
        account: two,
        amount: Amount::new(units(7)).unwrap(),
        category: CategoryChoice::Default(DefaultCategory::Expense(ExpenseCategory::Other)),
        occurred_at: at(0),
        note: None,
    };

    let held = Held::accounts(&stored.ledger, &[one, two]).await;
    let transfer = stored.recording(user, between(one, two, 10));
    let transactions = CapitalTransactionRepository::new(&stored.ledger.pools);
    let spent = tokio::spawn(async move {
        let id = TransactionId::generate();
        transactions
            .record(user, transaction_attempt(id, expense), at(2))
            .await
    });
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;

    assert_eq!(code(&transfer.await.unwrap()), None);
    assert_eq!(code(&spent.await.unwrap()), None);
    assert_eq!(stored.both(one, two).await, [units(90), units(3)]);
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn two_deletions_of_one_transfer_undo_it_once() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let one = stored.ledger.account(user, 100).await;
    let two = stored.ledger.account(user, 0).await;
    let id = stored.add(user, between(one, two, 10)).await.id;

    let row = "SELECT FROM barras.transfers WHERE id = ANY($1) FOR UPDATE";
    let held = Held::on(&stored.ledger, row, &[id.as_uuid()]).await;
    let deletions = [stored.deleting(user, id), stored.deleting(user, id)];
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;

    let mut codes = Vec::new();
    for deletion in deletions {
        codes.push(code(&deletion.await.unwrap()));
    }
    codes.sort_unstable();
    assert_eq!(codes, [None, Some("TRANSFER_NOT_FOUND")]);
    assert_eq!(stored.both(one, two).await, [units(100), units(0)]);
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_write_that_waits_for_the_archive_of_either_account_changes_neither() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let kept = stored.ledger.account(user, 100).await;
    let archived = stored.ledger.account(user, 0).await;
    let there = stored.add(user, between(kept, archived, 10)).await.id;
    stored.add(user, between(archived, kept, 10)).await;

    let mut archive = Held::accounts(&stored.ledger, &[archived]).await;
    let record = stored.recording(user, between(kept, archived, 5));
    let delete = stored.deleting(user, there);
    stored.ledger.waiting_for_a_lock(2).await;
    let statement = "UPDATE barras.accounts SET archived_at = now() WHERE id = ANY($1)";
    archive.run(statement, &[archived.as_uuid()]).await;
    archive.release().await;

    assert_eq!(code(&record.await.unwrap()), Some("ACCOUNT_NOT_FOUND"));
    assert_eq!(code(&delete.await.unwrap()), Some("ACCOUNT_NOT_FOUND"));
    assert_eq!(stored.both(kept, archived).await, [units(100), units(0)]);
    // Its transfers are still the person's to read.
    assert_eq!(stored.list(user, Some(archived)).await.len(), 2);
    stored.ledger.assert_adds_up().await;
}

// The purge holds the person first, then reaches the accounts and their transfers. A write that held
// a row of either while it waited would leave each waiting for the other.
#[tokio::test]
async fn a_write_waits_for_who_holds_the_person_with_nothing_the_purge_reaches() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let one = stored.ledger.account(user, 100).await;
    let two = stored.ledger.account(user, 0).await;
    let deleted = stored.add(user, between(one, two, 5)).await.id;

    let purge = Held::person(&stored.ledger, user).await;
    let record = stored.recording(user, between(one, two, 7));
    let delete = stored.deleting(user, deleted);
    stored.ledger.waiting_for_a_lock(2).await;
    purge.purge(user, &["transfers", "accounts"]).await;

    assert_eq!(code(&record.await.unwrap()), Some("ACCOUNT_NOT_FOUND"));
    assert_eq!(code(&delete.await.unwrap()), Some("TRANSFER_NOT_FOUND"));
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM barras.transfers")
        .fetch_one(&mut stored.ledger.connect().await)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_person_at_the_limit_records_no_more_and_a_deletion_makes_room() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let one = stored.ledger.account(user, 0).await;
    let two = stored.ledger.account(user, 0).await;
    let deleted = stored.add(user, between(one, two, 1)).await.id;
    // Balances that no write reads here are left out of the sum.
    let fill = "INSERT INTO barras.transfers \
                    (id, user_id, from_account_id, to_account_id, sent, received, occurred_at, \
                     created_at) \
                SELECT uuidv7(), ($1)[1], ($1)[2], ($1)[3], 1, 1, now(), now() \
                FROM generate_series(1, 99999)";
    let ids = [user.as_uuid(), one.as_uuid(), two.as_uuid()];
    stored.ledger.run(fill, &ids).await;

    let refused = stored.record(user, between(one, two, 1)).await;
    assert_eq!(code(&refused), Some("TRANSFER_LIMIT_REACHED"));
    assert_eq!(stored.both(one, two).await, [units(-1), units(1)]);

    let gone = stored.transfers.delete(user, deleted, at(2)).await;
    assert_eq!(code(&gone), None);
    let recorded = stored.record(user, between(one, two, 1)).await;
    assert_eq!(code(&recorded), None);
}

#[tokio::test]
async fn a_refused_write_changes_neither_account_and_records_nothing() {
    let stored = Stored::start().await;
    let ana = stored.ledger.user().await;
    let bea = stored.ledger.user().await;
    let mine = stored.ledger.account(ana, 100).await;
    let full = stored.ledger.account(ana, 999_999_999_999_999_999).await;
    let dollars = stored.ledger.account_in(ana, Currency::USD, 0).await;
    let theirs = stored.ledger.account(bea, 100).await;
    let of_bea = stored.ledger.account(bea, 0).await;
    let transfer_of_bea = stored.add(bea, between(theirs, of_bea, 5)).await;
    let none = AccountId::generate();

    let written = NewTransfer {
        received: Some(Amount::new(units(1)).unwrap()),
        ..between(mine, full, 1)
    };
    for (new, expected) in [
        (between(mine, theirs, 1), "ACCOUNT_NOT_FOUND"),
        (between(theirs, mine, 1), "ACCOUNT_NOT_FOUND"),
        (between(mine, none, 1), "ACCOUNT_NOT_FOUND"),
        (between(mine, dollars, 1), "CONVERTED_AMOUNT_NOT_VALID"),
        (written, "CONVERTED_AMOUNT_NOT_VALID"),
        (between(mine, full, 1), "BALANCE_OUT_OF_RANGE"),
    ] {
        assert_eq!(code(&stored.record(ana, new).await), Some(expected));
    }
    let deleted = stored
        .transfers
        .delete(ana, transfer_of_bea.id, at(2))
        .await;
    assert_eq!(code(&deleted), Some("TRANSFER_NOT_FOUND"));
    let limit = PageLimit::DEFAULT;
    let listed = stored.transfers.list(ana, Some(theirs), limit, None).await;
    assert_eq!(code(&listed), Some("ACCOUNT_NOT_FOUND"));

    assert_eq!(stored.ledger.balances(mine).await, (None, units(100)));
    assert_eq!(stored.list(ana, None).await, []);
    assert_eq!(stored.both(theirs, of_bea).await, [units(95), units(5)]);
    assert_eq!(stored.list(bea, None).await, [transfer_of_bea]);
}

#[tokio::test]
async fn the_list_goes_newest_first_then_by_id_a_page_at_a_time_and_by_account() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let one = stored.ledger.account(user, 0).await;
    let two = stored.ledger.account(user, 0).await;
    let three = stored.ledger.account_in(user, Currency::USD, 0).await;
    let mut expected = Vec::new();
    for (from, to, minutes) in [
        (one, two, 0),
        (two, one, 5),
        (two, three, 5),
        (three, two, 5),
    ] {
        let new = NewTransfer {
            occurred_at: at(minutes - 10),
            received: (from == three || to == three).then(|| Amount::new(units(2)).unwrap()),
            ..between(from, to, 1)
        };
        expected.push(stored.add(user, new).await);
    }
    expected.sort_by_key(|transfer| std::cmp::Reverse(TransferKey::of(transfer)));

    for account in [None, Some(one), Some(three)] {
        let of_it = expected.iter().filter(|transfer| {
            account.is_none_or(|account| transfer.money.accounts.ids().contains(&account))
        });
        let mut read = Vec::new();
        let mut after = None;
        loop {
            let limit = PageLimit::new(1).unwrap();
            let page = stored.transfers.list(user, account, limit, after).await;
            let page = page.unwrap();
            read.extend(page.items);
            let Some(next) = page.next else { break };
            after = Some(TransferKey::decode(next.as_str()).unwrap());
        }
        assert_eq!(read.iter().collect::<Vec<_>>(), of_it.collect::<Vec<_>>());
    }
    let unused = stored.ledger.account(user, 0).await;
    assert_eq!(stored.list(user, Some(unused)).await, []);
}

#[tokio::test]
async fn the_table_takes_what_the_domain_does_and_nothing_else() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let one = stored.ledger.account(user, 0).await;
    let two = stored.ledger.account(user, 0).await;
    let other = stored.ledger.user().await;
    let theirs = stored.ledger.account(other, 0).await;

    let long = format!("'{}'", "ñ".repeat(201));
    let (one, two) = (format!("'{one}'"), format!("'{two}'"));
    let theirs = format!("'{theirs}'");
    let check = |name: &str| Some(("23514".to_owned(), format!("transfers_{name}_check")));
    let key = |name: &str| Some(("23503".to_owned(), format!("transfers_{name}_account_fkey")));
    for (column, value, expected) in [
        ("sent", "0.01", None),
        ("sent", "999999999999999999.99", None),
        ("sent", "0", check("sent")),
        ("sent", "'NaN'", check("sent")),
        ("received", "0", check("received")),
        ("received", "-1", check("received")),
        ("occurred_at", "'1900-01-01 00:00:00-05'", None),
        (
            "occurred_at",
            "'1899-12-31 23:59:59-05'",
            check("occurred_at"),
        ),
        ("occurred_at", "'infinity'", check("occurred_at")),
        ("note", "'Pago'", None),
        ("note", "''", check("note")),
        ("note", "' Pago'", check("note")),
        ("note", long.as_str(), check("note")),
        ("to_account_id", one.as_str(), check("two_accounts")),
        ("from_account_id", theirs.as_str(), key("from")),
        ("to_account_id", theirs.as_str(), key("to")),
    ] {
        let mut values = [
            ("from_account_id", one.as_str()),
            ("to_account_id", two.as_str()),
            ("sent", "1"),
            ("received", "1"),
            ("occurred_at", "now()"),
            ("note", "NULL"),
        ];
        for set in &mut values {
            if set.0 == column {
                set.1 = value;
            }
        }
        let [from, to, sent, received, occurred_at, note] = values.map(|(_, value)| value);
        let statement = format!(
            "INSERT INTO barras.transfers \
                 (id, user_id, from_account_id, to_account_id, sent, received, occurred_at, note, \
                  created_at) \
             VALUES (uuidv7(), '{user}', {from}, {to}, {sent}, {received}, {occurred_at}, {note}, \
                     now())"
        );
        let refused = stored.ledger.refusal(statement).await;
        assert_eq!(refused, expected, "{column} = {value}");
    }
}

#[tokio::test]
async fn a_database_that_does_not_answer_is_the_code_of_an_outage() {
    let url = format!(
        "postgres://barras:barras@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(1).unwrap());
    let transfers = CapitalTransferRepository::new(&pools);
    let user = UserId::generate();
    let id = TransferId::generate();

    let new = between(AccountId::generate(), AccountId::generate(), 1);
    let recorded = transfers
        .record(user, transfer_attempt(id, new), at(0))
        .await;
    assert_eq!(code(&recorded), Some("CAPITAL_UNAVAILABLE"));
    let deleted = transfers.delete(user, id, at(0)).await;
    assert_eq!(code(&deleted), Some("CAPITAL_UNAVAILABLE"));
    let listed = transfers.list(user, None, PageLimit::DEFAULT, None).await;
    assert_eq!(code(&listed), Some("CAPITAL_UNAVAILABLE"));
}
