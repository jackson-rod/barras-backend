//! The repair that `infra/README.md` gives for after a rollback, run as it is written there against a
//! real Postgres: what an older commit leaves wrong, and every kind of write that moves a balance,
//! after which each opening balance adds up again but one that no opening balance could hold; and what
//! it lists: the money a deleted movement left astray, and the account it skipped. And the one of the
//! claims: what an older commit deleted is marked so, with no digest, and nothing else changes.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod ledger;

use barras_adapter_postgres::{
    CapitalInvestmentRepository, CapitalTransactionRepository, CapitalTransferRepository,
};
use barras_capital::domain::account::AccountId;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::category_choice::{CategoryChoice, DefaultCategory};
use barras_capital::domain::income_category::IncomeCategory;
use barras_capital::domain::investment::{InvestmentId, NewInvestment};
use barras_capital::domain::movement::{Movement, MovementFigures, MovementId};
use barras_capital::domain::movement_account::NamedAccount;
use barras_capital::domain::movement_kind::MovementKind;
use barras_capital::domain::name::Name;
use barras_capital::domain::quantity::{Quantity, UnitPrice};
use barras_capital::domain::transaction::{TransactionDetails, TransactionId};
use barras_capital::domain::transfer::{NewTransfer, TransferAccounts, TransferId};
use barras_capital::ports::{AccountStore, InvestmentStore, TransactionStore, TransferStore};
use barras_capital::testing::{
    investment_attempt, movement_attempt, transaction_attempt, transfer_attempt,
};
use barras_kernel::{Currency, ExpenseCategory, Institution, UserId};
use barras_testkit::repository_file;
use time::OffsetDateTime;
use uuid::Uuid;

use ledger::{Ledger, at, units};

const SALARY: CategoryChoice =
    CategoryChoice::Default(DefaultCategory::Income(IncomeCategory::Salary));
const GROCERIES: CategoryChoice =
    CategoryChoice::Default(DefaultCategory::Expense(ExpenseCategory::Groceries));

/// A claim's id, its digest and when its record was deleted.
type Claim = (Uuid, Option<Vec<u8>>, Option<OffsetDateTime>);

/// A person whose accounts every kind of write moves.
struct Person {
    ledger: Ledger,
    user: UserId,
    investments: CapitalInvestmentRepository,
}

impl Person {
    async fn new() -> Self {
        let ledger = Ledger::start().await;
        Self {
            user: ledger.user().await,
            investments: CapitalInvestmentRepository::new(&ledger.pools),
            ledger,
        }
    }

    async fn transaction(
        &self,
        account: AccountId,
        category: CategoryChoice,
        amount: i64,
    ) -> TransactionId {
        let details = TransactionDetails {
            account,
            amount: Amount::new(units(amount)).unwrap(),
            category,
            occurred_at: at(0),
            note: None,
        };
        let transactions = CapitalTransactionRepository::new(&self.ledger.pools);
        let id = TransactionId::generate();
        let recorded = transactions
            .record(self.user, transaction_attempt(id, details), at(1))
            .await;
        recorded.unwrap();
        id
    }

    async fn transfer(&self, from: AccountId, to: AccountId, amount: i64) -> TransferId {
        let new = NewTransfer {
            accounts: TransferAccounts::new(from, to).unwrap(),
            sent: Amount::new(units(amount)).unwrap(),
            received: None,
            occurred_at: at(0),
            note: None,
        };
        let transfers = CapitalTransferRepository::new(&self.ledger.pools);
        let id = TransferId::generate();
        let recorded = transfers
            .record(self.user, transfer_attempt(id, new), at(1))
            .await;
        recorded.unwrap();
        id
    }

    async fn investment(&self, class: AssetClass) -> InvestmentId {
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
            .create(self.user, investment_attempt(new), at(0))
            .await;
        opened.unwrap().into_record().id
    }

    /// A movement worth `amount`: one unit at that price, or the money itself.
    async fn movement(
        &self,
        investment: InvestmentId,
        kind: MovementKind,
        amount: i64,
        account: AccountId,
    ) -> MovementId {
        let figures = match kind {
            MovementKind::Buy | MovementKind::Sell => MovementFigures::Trade {
                quantity: Quantity::new(units(1)).unwrap(),
                unit_price: UnitPrice::new(units(amount)).unwrap(),
            },
            _ => MovementFigures::Cash {
                amount: Amount::new(units(amount)).unwrap(),
            },
        };
        let movement = Movement::new(MovementId::generate(), kind, at(0), figures).unwrap();
        let named = Some(NamedAccount {
            id: account,
            amount: None,
        });
        let recorded = self
            .investments
            .record(
                self.user,
                investment,
                movement_attempt(investment, movement, named),
                named,
                at(1),
            )
            .await;
        recorded.unwrap();
        movement.id()
    }
}

/// The scripts of `infra/README.md`, that of the opening balances and that of the claims.
fn repairs() -> [String; 2] {
    let guide = std::fs::read_to_string(repository_file("infra/README.md")).unwrap();
    let after = guide.split("<<'SQL'\n").skip(1);
    let scripts = after.map(|from| from.split_once("\nSQL\n").unwrap().0.to_owned());
    scripts.collect::<Vec<_>>().try_into().unwrap()
}

#[tokio::test]
async fn the_repair_makes_every_opening_balance_add_up_again() {
    let person = Person::new().await;
    let ledger = &person.ledger;
    let used = ledger.account(person.user, 1_000).await;
    let other = ledger.account(person.user, 50).await;
    let archived = ledger.account(person.user, 512).await;
    let untouched = ledger.account(person.user, 9).await;
    let full = ledger.account(person.user, 50).await;
    person.transaction(full, GROCERIES, 256).await;
    // Each amount is a power of two, so that no two terms left out of the sum hide each other.
    person.transaction(used, SALARY, 1).await;
    person.transaction(used, GROCERIES, 2).await;
    person.transfer(used, other, 4).await;
    let shares = person.investment(AssetClass::Stocks).await;
    person.movement(shares, MovementKind::Buy, 8, used).await;
    let gone = person.movement(shares, MovementKind::Buy, 16, used).await;
    person.movement(shares, MovementKind::Sell, 32, used).await;
    let deposit = person.investment(AssetClass::Bank).await;
    person
        .movement(deposit, MovementKind::Deposit, 512, archived)
        .await;
    person
        .movement(deposit, MovementKind::Deposit, 64, used)
        .await;
    person
        .movement(deposit, MovementKind::Withdrawal, 128, used)
        .await;
    let archive = ledger.accounts.archive(person.user, archived, at(2)).await;
    archive.unwrap();
    ledger.assert_adds_up().await;

    // The older code deletes a movement alone, and one older still writes a balance alone.
    let held = ledger.balance(used).await;
    let delete = "DELETE FROM barras.investment_movements WHERE id = ANY($1)";
    ledger.run(delete, &[gone.as_uuid()]).await;
    let correct = "UPDATE barras.accounts SET balance = 500 WHERE id = ANY($1)";
    ledger.run(correct, &[other.as_uuid()]).await;
    let stale = "UPDATE barras.accounts SET opening_balance = 3 WHERE id = ANY($1)";
    ledger.run(stale, &[archived.as_uuid()]).await;
    let most = "UPDATE barras.accounts SET balance = 999999999999999999.99 WHERE id = ANY($1)";
    ledger.run(most, &[full.as_uuid()]).await;

    let [repair, _] = repairs();
    let listed = ledger.script(&repair);

    // The money of the deleted buy, then what each other balance is away from its sum.
    let astray = |id: AccountId, drift: &str| format!("{id}|{drift}");
    let mut drifts = vec![
        astray(used, "16.00"),
        astray(other, "-446.00"),
        astray(archived, "-509.00"),
        astray(full, "-1000000000000000205.99"),
    ];
    drifts.sort_unstable();
    let skipped = astray(full, "1000000000000000255.99");
    let expected: Vec<String> = drifts.into_iter().chain([skipped]).collect();
    assert_eq!(listed.lines().collect::<Vec<_>>(), expected);

    // The money of the deleted buy is not back: the opening balance is lower by it.
    let opening = Some(units(1_000 - 16));
    assert_eq!(ledger.balances(used).await, (opening, held));
    let corrected = (Some(units(500 - 4)), units(500));
    assert_eq!(ledger.balances(other).await, corrected);
    let closed = (Some(units(512)), units(0));
    assert_eq!(ledger.balances(archived).await, closed);
    assert_eq!(ledger.balances(untouched).await, (None, units(9)));
    let most = "999999999999999999.99".parse().unwrap();
    assert_eq!(ledger.balances(full).await, (Some(units(50)), most));
    // Written by hand again, as the guide says, the skipped one adds up too.
    let correct = "UPDATE barras.accounts SET balance = -206 WHERE id = ANY($1)";
    ledger.run(correct, &[full.as_uuid()]).await;
    ledger.assert_adds_up().await;
}

#[tokio::test]
async fn the_claims_of_what_an_older_commit_deleted_are_marked_and_no_other() {
    let person = Person::new().await;
    let ledger = &person.ledger;
    let one = ledger.account(person.user, 100).await;
    let other = ledger.account(person.user, 100).await;
    let shares = person.investment(AssetClass::Stocks).await;
    let mut kept = vec![one.as_uuid(), other.as_uuid(), shares.as_uuid()];
    let mut gone = Vec::new();
    for ids in [&mut kept, &mut gone] {
        let transaction = person.transaction(one, SALARY, 1).await;
        let transfer = person.transfer(one, other, 2).await;
        let movement = person.movement(shares, MovementKind::Buy, 3, one).await;
        ids.extend([
            transaction.as_uuid(),
            transfer.as_uuid(),
            movement.as_uuid(),
        ]);
    }
    let read = "SELECT id, digest, deleted_at FROM barras.record_claims \
                WHERE id = ANY($1) ORDER BY id";
    let claims = async |ids: &[Uuid]| -> Vec<Claim> {
        let rows = sqlx::query_as(read).bind(ids.to_vec());
        rows.fetch_all(&mut ledger.connect().await).await.unwrap()
    };
    let before = claims(&kept).await;
    for table in ["transactions", "transfers", "investment_movements"] {
        let delete = format!("DELETE FROM barras.{table} WHERE id = ANY($1)");
        ledger.run(&delete, &gone).await;
    }

    let [_, repair] = repairs();
    ledger.script(&repair);

    let marked = claims(&gone).await;
    assert_eq!(marked.len(), 3);
    for (id, digest, deleted_at) in &marked {
        assert!(digest.is_none() && deleted_at.is_some(), "{id}");
    }
    assert_eq!(claims(&kept).await, before);
    ledger.script(&repair);
    assert_eq!(claims(&gone).await, marked);
}
