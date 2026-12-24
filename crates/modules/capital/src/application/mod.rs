//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod archive_account;
mod archive_category;
mod archive_investment;
mod create_account;
mod create_category;
mod create_investment;
mod delete_movement;
mod get_dashboard;
mod list_accounts;
mod list_categories;
mod list_investments;
mod list_movements;
mod record_movement;
mod record_snapshots;
mod rename_category;
mod services;
mod update_account;
mod update_investment;

pub use archive_account::{ArchiveAccount, ArchiveAccountInput};
pub use archive_category::{ArchiveCategory, ArchiveCategoryInput};
pub use archive_investment::{ArchiveInvestment, ArchiveInvestmentInput};
pub use create_account::{CreateAccount, CreateAccountInput};
pub use create_category::{CreateCategory, CreateCategoryInput};
pub use create_investment::{CreateInvestment, CreateInvestmentInput};
pub use delete_movement::{DeleteMovement, DeleteMovementInput};
pub use get_dashboard::GetDashboard;
pub use list_accounts::ListAccounts;
pub use list_categories::{ListCategories, ListCategoriesOutput};
pub use list_investments::{ListInvestments, ListInvestmentsOutput};
pub use list_movements::{ListMovements, ListMovementsInput};
pub use record_movement::{RecordMovement, RecordMovementInput};
pub use record_snapshots::{RecordSnapshots, RecordedSnapshots};
pub use rename_category::{RenameCategory, RenameCategoryInput};
pub use update_account::{UpdateAccount, UpdateAccountInput};
pub use update_investment::{UpdateInvestment, UpdateInvestmentInput};

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Debug;

    use barras_kernel::{AppError, Currency, Institution, InstrumentId, PageLimit, UserId};
    use rust_decimal::Decimal;
    use time::{Duration, OffsetDateTime};

    use crate::application::{
        ArchiveCategoryInput, ArchiveInvestmentInput, CreateAccountInput, CreateCategoryInput,
        CreateInvestmentInput, ListMovementsInput, RecordMovementInput,
    };
    use crate::domain::account::Account;
    use crate::domain::account_kind::AccountKind;
    use crate::domain::amount::{Amount, Value};
    use crate::domain::asset_class::AssetClass;
    use crate::domain::balance::{Balance, EnteredBalance};
    use crate::domain::category::{Category, CategoryId};
    use crate::domain::errors::CapitalError;
    use crate::domain::investment::{Investment, InvestmentId};
    use crate::domain::movement::{Movement, MovementFigures, NewMovement};
    use crate::domain::movement_kind::MovementKind;
    use crate::domain::name::Name;
    use crate::domain::quantity::{HeldQuantity, Quantity, UnitPrice};
    use crate::domain::transaction_kind::TransactionKind;
    use crate::ports::Recorded;
    use crate::testing::Fakes;

    pub(crate) fn balance(cents: i64) -> Balance {
        Balance::new(Decimal::new(cents, 2)).unwrap()
    }

    pub(crate) fn entered(cents: i64) -> EnteredBalance {
        EnteredBalance::new(Decimal::new(cents, 2)).unwrap()
    }

    pub(crate) fn name(text: &str) -> Name {
        Name::parse(text).unwrap()
    }

    /// A savings account at Bancolombia, in pesos, holding `cents`.
    pub(crate) fn bank(user: UserId, cents: i64) -> CreateAccountInput {
        CreateAccountInput {
            user,
            name: name("Ahorros"),
            kind: AccountKind::Bank,
            institution: Some(Institution::Bancolombia),
            currency: Currency::COP,
            balance: entered(cents),
        }
    }

    /// Cash in dollars, holding `cents`.
    pub(crate) fn cash(user: UserId, cents: i64) -> CreateAccountInput {
        CreateAccountInput {
            user,
            name: name("Billetera"),
            kind: AccountKind::Cash,
            institution: None,
            currency: Currency::USD,
            balance: entered(cents),
        }
    }

    /// Creates the account as its person would, at the fakes' time.
    pub(crate) async fn open(fakes: &Fakes, input: CreateAccountInput) -> Account {
        fakes.create_account().execute(input).await.unwrap()
    }

    /// A category of the person's own.
    pub(crate) fn category(user: UserId, kind: TransactionKind, text: &str) -> CreateCategoryInput {
        CreateCategoryInput {
            user,
            kind,
            name: name(text),
        }
    }

    /// Creates the category as its person would, at the fakes' time.
    pub(crate) async fn add(fakes: &Fakes, input: CreateCategoryInput) -> Category {
        fakes.create_category().execute(input).await.unwrap()
    }

    /// Archives the person's category at the fakes' time.
    pub(crate) async fn retire(fakes: &Fakes, user: UserId, id: CategoryId) {
        let input = ArchiveCategoryInput { user, id };
        fakes.archive_category().execute(input).await.unwrap();
    }

    /// The person's own categories, as the list gives them.
    pub(crate) async fn own_of(fakes: &Fakes, user: UserId) -> Vec<Category> {
        fakes.list_categories().execute(user).await.unwrap().own
    }

    /// The three ways an id reaches no category a person may change: another person's, one they
    /// archived, and one no one has. No answer may tell them apart.
    pub(crate) async fn categories_out_of_reach(fakes: &Fakes) -> [(UserId, CategoryId); 3] {
        let user = UserId::generate();
        let expense = TransactionKind::Expense;
        let another = category(UserId::generate(), expense, "Mascotas");
        let another = add(fakes, another).await.id;
        let archived = add(fakes, category(user, expense, "Regalos")).await.id;
        retire(fakes, user, archived).await;
        [
            (user, another),
            (user, archived),
            (user, CategoryId::generate()),
        ]
    }

    /// Bitcoin at Binance, in dollars.
    pub(crate) fn crypto(user: UserId) -> CreateInvestmentInput {
        CreateInvestmentInput {
            user,
            name: name("BTC"),
            class: AssetClass::Crypto,
            institution: Institution::Binance,
            currency: Currency::USD,
            instrument: None,
        }
    }

    /// Crypto that follows the instrument.
    pub(crate) fn coins(user: UserId, instrument: InstrumentId) -> CreateInvestmentInput {
        CreateInvestmentInput {
            instrument: Some(instrument),
            ..crypto(user)
        }
    }

    /// A CDT at Bancolombia, in pesos.
    pub(crate) fn cdt(user: UserId) -> CreateInvestmentInput {
        CreateInvestmentInput {
            user,
            name: name("CDT 90 días"),
            class: AssetClass::Bank,
            institution: Institution::Bancolombia,
            currency: Currency::COP,
            instrument: None,
        }
    }

    /// Creates the investment as its person would, at the fakes' time.
    pub(crate) async fn invest(fakes: &Fakes, input: CreateInvestmentInput) -> Investment {
        fakes.create_investment().execute(input).await.unwrap()
    }

    /// The person's investments as they are stored, whatever values them.
    pub(crate) async fn stored_of(fakes: &Fakes, user: UserId) -> Vec<Investment> {
        let listed = fakes.list_investments().execute(user).await.unwrap();
        let listed = listed.investments.into_iter();
        listed.map(|valued| valued.investment).collect()
    }

    /// So many days before the fakes' first time.
    pub(crate) fn ago(days: i64) -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH - Duration::days(days)
    }

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn trade(kind: MovementKind, quantity: &str, price: &str, at: OffsetDateTime) -> NewMovement {
        let figures = MovementFigures::Trade {
            quantity: Quantity::parse(quantity).unwrap(),
            unit_price: UnitPrice::parse(price).unwrap(),
        };
        NewMovement::new(kind, at, figures).unwrap()
    }

    pub(crate) fn buy(quantity: &str, unit_price: &str, at: OffsetDateTime) -> NewMovement {
        trade(MovementKind::Buy, quantity, unit_price, at)
    }

    pub(crate) fn sell(quantity: &str, unit_price: &str, at: OffsetDateTime) -> NewMovement {
        trade(MovementKind::Sell, quantity, unit_price, at)
    }

    pub(crate) fn price_update(unit_price: &str, at: OffsetDateTime) -> NewMovement {
        let figures = MovementFigures::Price {
            unit_price: UnitPrice::parse(unit_price).unwrap(),
        };
        NewMovement::new(MovementKind::PriceUpdate, at, figures).unwrap()
    }

    /// A movement of money of `kind`, one a bank product takes.
    pub(crate) fn money(kind: MovementKind, amount: &str, at: OffsetDateTime) -> NewMovement {
        let figures = MovementFigures::Cash {
            amount: Amount::new(decimal(amount)).unwrap(),
        };
        NewMovement::new(kind, at, figures).unwrap()
    }

    /// Records the movement as its person would, at the fakes' time.
    pub(crate) async fn record(
        fakes: &Fakes,
        user: UserId,
        investment: InvestmentId,
        movement: NewMovement,
    ) -> Recorded {
        let input = RecordMovementInput {
            user,
            investment,
            movement,
        };
        fakes.record_movement().execute(input).await.unwrap()
    }

    /// The investment's movements, newest first, as its first page gives them.
    pub(crate) async fn movements_of(
        fakes: &Fakes,
        user: UserId,
        investment: InvestmentId,
    ) -> Vec<Movement> {
        let input = ListMovementsInput {
            user,
            investment,
            limit: PageLimit::DEFAULT,
            after: None,
        };
        fakes.list_movements().execute(input).await.unwrap().items
    }

    /// Asserts the three figures that an investment's movements give it.
    pub(crate) fn assert_holds(
        investment: &Investment,
        quantity: &str,
        last_price: Option<&str>,
        value: &str,
    ) {
        assert_eq!(
            (investment.quantity, investment.last_price, investment.value),
            (
                HeldQuantity::new(decimal(quantity)).unwrap(),
                last_price.map(|price| UnitPrice::parse(price).unwrap()),
                Value::new(decimal(value)).unwrap()
            )
        );
    }

    /// The three ways an id reaches no investment of the person asking: another person's, one
    /// they archived, and one no one has. No answer may tell them apart.
    pub(crate) async fn out_of_reach(fakes: &Fakes) -> [(UserId, InvestmentId); 3] {
        let user = UserId::generate();
        let another = invest(fakes, crypto(UserId::generate())).await.id;
        let archived = invest(fakes, crypto(user)).await.id;
        let archive = ArchiveInvestmentInput { user, id: archived };
        fakes.archive_investment().execute(archive).await.unwrap();
        [
            (user, another),
            (user, archived),
            (user, InvestmentId::generate()),
        ]
    }

    /// Asserts that a use case failed with the error of `code`.
    pub(crate) fn assert_code<T: Debug>(result: Result<T, CapitalError>, code: &str) {
        assert_eq!(result.unwrap_err().code(), code);
    }

    /// Asserts that a use case failed as it does while the store is down.
    pub(crate) fn assert_unavailable<T: Debug>(result: Result<T, CapitalError>) {
        assert_code(result, CapitalError::UNAVAILABLE);
    }
}
