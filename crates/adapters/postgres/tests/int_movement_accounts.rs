//! The account the money of a movement comes out of or goes into, against a real Postgres in a
//! container of each test's own: each write kept with the balance it moves, in one currency and in
//! two; a movement deleted with its account active, overdrawn and archived; what the holding
//! refuses, with no balance changed; two buys from one account, a deletion beside an expense and
//! beside the archive of its account, and writes beside the purge, each made to wait for the other, after which every balance is still its opening one and all that moved
//! it; and the CHECKs and the key of the two columns.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod ledger;

use barras_adapter_postgres::{CapitalInvestmentRepository, CapitalTransactionRepository};
use barras_capital::domain::account::AccountId;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::category_choice::{CategoryChoice, DefaultCategory};
use barras_capital::domain::claim::Made;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::investment::{InvestmentId, NewInvestment};
use barras_capital::domain::movement::{Movement, MovementFigures, MovementId};
use barras_capital::domain::movement_account::NamedAccount;
use barras_capital::domain::movement_kind::MovementKind::{self, Buy, Deposit, Sell};
use barras_capital::domain::name::Name;
use barras_capital::domain::quantity::{Quantity, UnitPrice};
use barras_capital::domain::transaction::{TransactionDetails, TransactionId};
use barras_capital::ports::{InvestmentStore, Recorded, TransactionStore, Unrecorded};
use barras_capital::testing::{investment_attempt, movement_attempt, transaction_attempt};
use barras_kernel::{Currency, ExpenseCategory, Institution, PageLimit, UserId};
use rust_decimal::Decimal;
use tokio::task::JoinHandle;

use ledger::{Held, Ledger, at, code, units};

/// `quantity` units at 10 each.
fn trade(kind: MovementKind, quantity: i64) -> Movement {
    let figures = MovementFigures::Trade {
        quantity: Quantity::new(units(quantity)).unwrap(),
        unit_price: UnitPrice::new(units(10)).unwrap(),
    };
    Movement::new(MovementId::generate(), kind, at(0), figures).unwrap()
}

fn own(id: AccountId) -> Option<NamedAccount> {
    Some(NamedAccount { id, amount: None })
}

struct Stored {
    ledger: Ledger,
    investments: CapitalInvestmentRepository,
}

impl Stored {
    async fn start() -> Self {
        let ledger = Ledger::start().await;
        Self {
            investments: CapitalInvestmentRepository::new(&ledger.pools),
            ledger,
        }
    }

    /// An investment in pesos that holds nothing.
    async fn investment(&self, user: UserId, class: AssetClass) -> InvestmentId {
        let new = NewInvestment {
            id: InvestmentId::generate(),
            name: Name::parse("Inversión").unwrap(),
            class,
            institution: Institution::Bancolombia,
            currency: Currency::COP,
            instrument: None,
        };
        let opened = self
            .investments
            .create(user, investment_attempt(new), at(0))
            .await;
        opened.unwrap().into_record().id
    }

    /// A write that goes on while the test does.
    fn recording(
        &self,
        user: UserId,
        id: InvestmentId,
        movement: Movement,
        account: Option<NamedAccount>,
    ) -> JoinHandle<Result<Recorded, CapitalError>> {
        let store = self.investments.clone();
        tokio::spawn(async move {
            store
                .record(
                    user,
                    id,
                    movement_attempt(id, movement, account),
                    account,
                    at(1),
                )
                .await
                .map(Made::into_record)
        })
    }

    async fn record(
        &self,
        user: UserId,
        id: InvestmentId,
        movement: Movement,
        account: Option<NamedAccount>,
    ) -> Result<Recorded, CapitalError> {
        self.recording(user, id, movement, account).await.unwrap()
    }

    fn deleting(
        &self,
        user: UserId,
        id: InvestmentId,
        movement: MovementId,
    ) -> JoinHandle<Result<Unrecorded, CapitalError>> {
        let store = self.investments.clone();
        tokio::spawn(async move { store.delete(user, id, movement, at(2)).await })
    }

    async fn movements(&self, user: UserId, id: InvestmentId) -> Vec<Movement> {
        let page = self
            .investments
            .movements(user, id, PageLimit::DEFAULT, None);
        page.await.unwrap().items
    }
}

#[tokio::test]
async fn each_movement_is_kept_with_what_it_moved_in_one_currency_and_in_two() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let pesos = stored.ledger.account(user, 25).await;
    let dollars = stored.ledger.account_in(user, Currency::USD, 1).await;
    let id = stored.investment(user, AssetClass::Crypto).await;
    let written = Amount::new(Decimal::new(25, 2)).unwrap();
    let converted = Some(NamedAccount {
        id: dollars,
        amount: Some(written),
    });

    let bought = stored.record(user, id, trade(Buy, 3), own(pesos)).await;
    let bought = bought.unwrap();
    let moved = bought.movement.account().unwrap();
    assert_eq!((moved.id, moved.amount.amount()), (pesos, units(30)));
    let after = bought.account.unwrap();
    assert_eq!((after.id, after.balance.amount()), (pesos, units(-5)));
    let sold = stored.record(user, id, trade(Sell, 1), converted).await;
    let sold = sold.unwrap();
    assert_eq!(sold.account.unwrap().balance.amount(), Decimal::new(125, 2));
    let bare = stored.record(user, id, trade(Buy, 1), None).await.unwrap();
    assert_eq!((bare.account, bare.movement.account()), (None, None));

    let opened = stored.ledger.balances(pesos).await;
    assert_eq!(opened, (Some(units(25)), units(-5)));
    let kept = stored.movements(user, id).await;
    for movement in [bought.movement, sold.movement, bare.movement] {
        assert!(kept.contains(&movement), "{movement:?}");
    }
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_deletion_gives_back_to_an_account_active_overdrawn_or_archived() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let id = stored.investment(user, AssetClass::Bank).await;
    let figures = MovementFigures::Cash {
        amount: Amount::new(units(30)).unwrap(),
    };
    for (held, archived, after) in [(50, false, 50), (10, false, 10), (30, true, 0)] {
        let account = stored.ledger.account(user, held).await;
        let movement = Movement::new(MovementId::generate(), Deposit, at(0), figures).unwrap();
        let recorded = stored.record(user, id, movement, own(account)).await;
        assert_eq!(code(&recorded), None);
        assert_eq!(stored.ledger.balance(account).await, units(held - 30));
        if archived {
            let archive = "UPDATE barras.accounts SET archived_at = now() WHERE id = ANY($1)";
            stored.ledger.run(archive, &[account.as_uuid()]).await;
        }

        let deleted = stored.deleting(user, id, movement.id()).await.unwrap();

        let given = deleted.unwrap().account.unwrap();
        assert_eq!((given.id, given.balance.amount()), (account, units(after)));
        let stored_now = stored.ledger.balances(account).await;
        assert_eq!(stored_now, (Some(units(after)), units(after)));
        stored.ledger.assert_adds_up().await;
    }
    assert_eq!(stored.movements(user, id).await, []);

    // A sale whose money was spent since: what it brought goes, and the account ends below 0.
    let account = stored.ledger.account(user, 0).await;
    let coins = stored.investment(user, AssetClass::Crypto).await;
    let bought = stored.record(user, coins, trade(Buy, 5), None).await;
    assert_eq!(code(&bought), None);
    let sold = stored
        .record(user, coins, trade(Sell, 3), own(account))
        .await;
    let spent = stored
        .record(user, coins, trade(Buy, 2), own(account))
        .await;
    assert_eq!(code(&spent), None);
    let sold = sold.unwrap().movement.id();
    let deleted = stored.deleting(user, coins, sold).await.unwrap();
    assert_eq!(code(&deleted), None);
    let left = stored.ledger.balances(account).await;
    assert_eq!(left, (Some(units(0)), units(-20)));
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_refused_write_changes_no_balance_and_no_holding() {
    let stored = Stored::start().await;
    let ana = stored.ledger.user().await;
    let bea = stored.ledger.user().await;
    let mine = stored.ledger.account(ana, 100).await;
    let full = stored.ledger.account(ana, 999_999_999_999_999_999).await;
    let dollars = stored.ledger.account_in(ana, Currency::USD, 0).await;
    let theirs = stored.ledger.account(bea, 100).await;
    let id = stored.investment(ana, AssetClass::Crypto).await;
    let bought = stored.record(ana, id, trade(Buy, 2), own(mine)).await;
    let bought = bought.unwrap().movement;
    stored.record(ana, id, trade(Sell, 1), None).await.unwrap();

    for (movement, account, expected) in [
        (trade(Sell, 2), mine, "HOLDING_WOULD_BE_NEGATIVE"),
        (trade(Buy, 1), theirs, "ACCOUNT_NOT_FOUND"),
        (trade(Buy, 1), AccountId::generate(), "ACCOUNT_NOT_FOUND"),
        (trade(Buy, 1), dollars, "CONVERTED_AMOUNT_NOT_VALID"),
        (trade(Sell, 1), full, "BALANCE_OUT_OF_RANGE"),
    ] {
        let refused = stored.record(ana, id, movement, own(account)).await;
        assert_eq!(code(&refused), Some(expected));
    }
    let refused = stored.deleting(ana, id, bought.id()).await.unwrap();
    assert_eq!(code(&refused), Some("HOLDING_WOULD_BE_NEGATIVE"));

    assert_eq!(stored.ledger.balance(mine).await, units(80));
    for (untouched, held) in [(full, 999_999_999_999_999_999), (dollars, 0), (theirs, 100)] {
        let balances = stored.ledger.balances(untouched).await;
        assert_eq!(balances, (None, units(held)));
    }
    assert_eq!(stored.movements(ana, id).await.len(), 2);
}

#[tokio::test]
async fn two_buys_from_one_account_both_count() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 100).await;
    let one = stored.investment(user, AssetClass::Crypto).await;
    let other = stored.investment(user, AssetClass::Crypto).await;

    let held = Held::accounts(&stored.ledger, &[account]).await;
    let buys = [
        stored.recording(user, one, trade(Buy, 3), own(account)),
        stored.recording(user, other, trade(Buy, 4), own(account)),
    ];
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;

    for buy in buys {
        assert_eq!(code(&buy.await.unwrap()), None);
    }
    let balances = stored.ledger.balances(account).await;
    assert_eq!(balances, (Some(units(100)), units(30)));
    stored.ledger.assert_adds_up().await;
}

// As for a transaction: the purge holds the person first, then reaches the rest. A write that names
// no account holds them first too.
// The expense waits first, so it is stored first: a deletion that did not wait to read the account
// would write over it.
#[tokio::test]
async fn a_deletion_beside_an_expense_of_its_account_keeps_both() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 100).await;
    let id = stored.investment(user, AssetClass::Crypto).await;
    let bought = stored.record(user, id, trade(Buy, 3), own(account)).await;
    let bought = bought.unwrap().movement.id();

    let held = Held::accounts(&stored.ledger, &[account]).await;
    let transactions = CapitalTransactionRepository::new(&stored.ledger.pools);
    let details = TransactionDetails {
        account,
        amount: Amount::new(units(7)).unwrap(),
        category: CategoryChoice::Default(DefaultCategory::Expense(ExpenseCategory::Other)),
        occurred_at: at(0),
        note: None,
    };
    let expense = tokio::spawn(async move {
        let id = TransactionId::generate();
        transactions
            .record(user, transaction_attempt(id, details), at(2))
            .await
    });
    stored.ledger.waiting_for_a_lock(1).await;
    let deletion = stored.deleting(user, id, bought);
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;

    assert_eq!(code(&expense.await.unwrap()), None);
    assert_eq!(code(&deletion.await.unwrap()), None);
    let balances = stored.ledger.balances(account).await;
    assert_eq!(balances, (Some(units(100)), units(93)));
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_deletion_that_waits_for_the_archive_of_its_account_leaves_it_empty() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 30).await;
    let id = stored.investment(user, AssetClass::Crypto).await;
    let bought = stored.record(user, id, trade(Buy, 3), own(account)).await;
    let bought = bought.unwrap().movement.id();

    let mut archive = Held::accounts(&stored.ledger, &[account]).await;
    let deletion = stored.deleting(user, id, bought);
    stored.ledger.waiting_for_a_lock(1).await;
    let statement = "UPDATE barras.accounts SET archived_at = now() WHERE id = ANY($1)";
    archive.run(statement, &[account.as_uuid()]).await;
    archive.release().await;

    assert_eq!(code(&deletion.await.unwrap()), None);
    let balances = stored.ledger.balances(account).await;
    assert_eq!(balances, (Some(units(0)), units(0)));
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_write_waits_for_who_holds_the_person_with_nothing_the_purge_reaches() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let account = stored.ledger.account(user, 100).await;
    let id = stored.investment(user, AssetClass::Crypto).await;
    let bought = stored.record(user, id, trade(Buy, 3), own(account)).await;
    let bought = bought.unwrap().movement.id();

    let purge = Held::person(&stored.ledger, user).await;
    let record = stored.recording(user, id, trade(Buy, 1), own(account));
    let bare = stored.recording(user, id, trade(Buy, 1), None);
    let delete = stored.deleting(user, id, bought);
    stored.ledger.waiting_for_a_lock(3).await;
    let reached = ["investment_movements", "investments", "accounts"];
    purge.purge(user, &reached).await;

    for refused in [code(&record.await.unwrap()), code(&bare.await.unwrap())] {
        assert_eq!(refused, Some("INVESTMENT_NOT_FOUND"));
    }
    assert_eq!(code(&delete.await.unwrap()), Some("INVESTMENT_NOT_FOUND"));
}

#[tokio::test]
async fn the_columns_take_what_the_domain_does_and_nothing_else() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let mine = format!("'{}'", stored.ledger.account(user, 0).await);
    let other = stored.ledger.user().await;
    let theirs = format!("'{}'", stored.ledger.account(other, 0).await);
    let id = stored.investment(user, AssetClass::Crypto).await;

    let trade = "1, 1, NULL";
    let cash = "NULL, NULL, 1";
    let check = |name: &str| {
        let name = format!("investment_movements_{name}_check");
        Some(("23514".to_owned(), name))
    };
    let key = Some((
        "23503".to_owned(),
        "investment_movements_account_fkey".to_owned(),
    ));
    let mine = mine.as_str();
    for (kind, figures, account, amount, expected) in [
        ("buy", trade, mine, "0", None),
        ("sell", trade, mine, "999999999999999999.99", None),
        ("deposit", cash, mine, "1", None),
        ("withdrawal", cash, mine, "1", None),
        ("buy", trade, "NULL", "NULL", None),
        ("buy", trade, mine, "-0.01", check("account_amount")),
        ("buy", trade, mine, "'NaN'", check("account_amount")),
        ("buy", trade, mine, "NULL", check("account_whole")),
        ("buy", trade, "NULL", "1", check("account_whole")),
        ("interest", cash, mine, "1", check("account_fits_kind")),
        ("dividend", cash, mine, "1", check("account_fits_kind")),
        (
            "price_update",
            "NULL, 1, NULL",
            mine,
            "1",
            check("account_fits_kind"),
        ),
        ("buy", trade, theirs.as_str(), "1", key),
    ] {
        let statement = format!(
            "INSERT INTO barras.investment_movements \
                 (id, investment_id, user_id, kind, occurred_at, created_at, quantity, unit_price, \
                  amount, account_id, account_amount) \
             VALUES (uuidv7(), '{id}', '{user}', '{kind}', now(), now(), {figures}, {account}, \
                     {amount})"
        );
        let refused = stored.ledger.refusal(statement).await;
        assert_eq!(refused, expected, "{kind} {account} {amount}");
    }
}
