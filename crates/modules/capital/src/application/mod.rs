//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod archive_account;
mod archive_category;
mod archive_investment;
mod change_repetition;
mod confirm_draft;
mod convert_sums;
mod create_account;
mod create_category;
mod create_investment;
mod delete_movement;
mod delete_transaction;
mod delete_transfer;
mod discard_draft;
mod edit_transaction;
mod expire_drafts;
mod get_dashboard;
mod get_draft;
mod get_month;
mod get_place_currencies;
mod get_places;
mod get_spending;
mod keep_reading;
mod list_accounts;
mod list_categories;
mod list_drafts;
mod list_investments;
mod list_movements;
mod list_repetitions;
mod list_transactions;
mod list_transfers;
mod read_receipt;
mod record_movement;
mod record_repetitions;
mod record_snapshots;
mod record_transaction;
mod record_transfer;
mod rename_category;
mod services;
mod stop_repetition;
mod update_account;
mod update_investment;

pub use archive_account::{ArchiveAccount, ArchiveAccountInput};
pub use archive_category::{ArchiveCategory, ArchiveCategoryInput};
pub use archive_investment::{ArchiveInvestment, ArchiveInvestmentInput};
pub use change_repetition::{ChangeRepetition, ChangeRepetitionInput};
pub use confirm_draft::{ConfirmDraft, ConfirmDraftInput};
pub use convert_sums::ConvertSums;
pub use create_account::{CreateAccount, CreateAccountInput};
pub use create_category::{CreateCategory, CreateCategoryInput};
pub use create_investment::{CreateInvestment, CreateInvestmentInput};
pub use delete_movement::{DeleteMovement, DeleteMovementInput};
pub use delete_transaction::{DeleteTransaction, DeleteTransactionInput};
pub use delete_transfer::{DeleteTransfer, DeleteTransferInput};
pub use discard_draft::{DiscardDraft, DiscardDraftInput};
pub use edit_transaction::{EditTransaction, EditTransactionInput};
pub use expire_drafts::ExpireDrafts;
pub use get_dashboard::GetDashboard;
pub use get_draft::{GetDraft, GetDraftInput};
pub use get_month::{GetMonth, GetMonthInput};
pub use get_place_currencies::GetPlaceCurrencies;
pub use get_places::GetPlaces;
pub use get_spending::{GetSpending, PeriodFlows, Spending};
pub use keep_reading::{KeepReading, KeepReadingInput};
pub use list_accounts::ListAccounts;
pub use list_categories::{ListCategories, ListCategoriesOutput};
pub use list_drafts::{ListDrafts, ListDraftsInput};
pub use list_investments::{ListInvestments, ListInvestmentsOutput};
pub use list_movements::{ListMovements, ListMovementsInput};
pub use list_repetitions::ListRepetitions;
pub use list_transactions::{ListTransactions, ListTransactionsInput};
pub use list_transfers::{ListTransfers, ListTransfersInput};
pub use read_receipt::{ReadReceipt, ReadReceiptInput};
pub use record_movement::{RecordMovement, RecordMovementInput};
pub use record_repetitions::{RecordRepetitions, RecordedRepetitions};
pub use record_snapshots::{RecordSnapshots, RecordedSnapshots};
pub use record_transaction::{RecordTransaction, RecordTransactionInput};
pub use record_transfer::{RecordTransfer, RecordTransferInput};
pub use rename_category::{RenameCategory, RenameCategoryInput};
pub use stop_repetition::{StopRepetition, StopRepetitionInput};
pub use update_account::{UpdateAccount, UpdateAccountInput};
pub use update_investment::{UpdateInvestment, UpdateInvestmentInput};

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Debug;

    use barras_kernel::{
        AppError, Clock, Currency, Institution, InstrumentId, PageLimit, UserId, uuid_at,
    };
    use rust_decimal::Decimal;
    use time::{Duration, OffsetDateTime};

    use crate::application::{
        ArchiveAccountInput, ArchiveCategoryInput, ArchiveInvestmentInput, ConfirmDraftInput,
        CreateAccountInput, CreateCategoryInput, CreateInvestmentInput, DiscardDraftInput,
        KeepReadingInput, ListDraftsInput, ListMovementsInput, ListTransactionsInput,
        ListTransfersInput, RecordMovementInput, RecordTransactionInput, RecordTransferInput,
    };
    use crate::domain::account::{Account, AccountId};
    use crate::domain::account_kind::AccountKind;
    use crate::domain::amount::{Amount, Value};
    use crate::domain::asset_class::AssetClass;
    use crate::domain::balance::Balance;
    use crate::domain::category::{Category, CategoryId};
    use crate::domain::category_choice::{CategoryChoice, DefaultCategory};
    use crate::domain::claim::Made;
    use crate::domain::draft::{Draft, DraftId, DraftSource, ReadKind, ReadParts};
    use crate::domain::errors::CapitalError;
    use crate::domain::investment::{Investment, InvestmentId};
    use crate::domain::merchant::Merchant;
    use crate::domain::movement::{Movement, MovementFigures, MovementId, NewMovement};
    use crate::domain::movement_account::NamedAccount;
    use crate::domain::movement_kind::MovementKind;
    use crate::domain::name::Name;
    use crate::domain::quantity::{HeldQuantity, Quantity, UnitPrice};
    use crate::domain::repetition::{Repetition, RepetitionId};
    use crate::domain::transaction::{Transaction, TransactionDetails, TransactionId};
    use crate::domain::transaction_kind::TransactionKind;
    use crate::domain::transfer::{
        NewTransfer, Transfer, TransferAccounts, TransferId, Transferred,
    };
    use crate::ports::{Recorded, TransactionRecorded};
    use crate::testing::Fakes;

    pub(crate) fn balance(cents: i64) -> Balance {
        Balance::new(Decimal::new(cents, 2)).unwrap()
    }

    pub(crate) fn name(text: &str) -> Name {
        Name::parse(text).unwrap()
    }

    /// A savings account at Bancolombia, in pesos, holding `cents`.
    pub(crate) fn bank(user: UserId, cents: i64) -> CreateAccountInput {
        CreateAccountInput {
            user,
            id: AccountId::from_uuid(uuid_at(OffsetDateTime::UNIX_EPOCH)),
            name: name("Ahorros"),
            kind: AccountKind::Bank,
            institution: Some(Institution::Bancolombia),
            currency: Currency::COP,
            balance: balance(cents),
        }
    }

    /// Cash in dollars, holding `cents`.
    pub(crate) fn cash(user: UserId, cents: i64) -> CreateAccountInput {
        CreateAccountInput {
            user,
            id: AccountId::from_uuid(uuid_at(OffsetDateTime::UNIX_EPOCH)),
            name: name("Billetera"),
            kind: AccountKind::Cash,
            institution: None,
            currency: Currency::USD,
            balance: balance(cents),
        }
    }

    /// Creates the account as its person would, at the fakes' time and under an id made then.
    pub(crate) async fn open(fakes: &Fakes, input: CreateAccountInput) -> Account {
        let id = AccountId::from_uuid(uuid_at(fakes.clock.now()));
        let input = CreateAccountInput { id, ..input };
        let made = fakes.create_account().execute(input).await;
        made.unwrap().into_record()
    }

    /// Archives the person's account, which holds nothing.
    pub(crate) async fn close(fakes: &Fakes, user: UserId, id: AccountId) {
        let input = ArchiveAccountInput { user, id };
        fakes.archive_account().execute(input).await.unwrap();
    }

    /// The person's active accounts.
    pub(crate) async fn accounts_of(fakes: &Fakes, user: UserId) -> Vec<Account> {
        fakes.list_accounts().execute(user).await.unwrap()
    }

    /// The three ways an id reaches no account a person may change: another person's, one they
    /// archived, and one no one has. No answer may tell them apart.
    pub(crate) async fn accounts_out_of_reach(fakes: &Fakes) -> [(UserId, AccountId); 3] {
        let another = open(fakes, bank(UserId::generate(), 0)).await.id;
        let archiver = UserId::generate();
        let archived = open(fakes, bank(archiver, 0)).await.id;
        close(fakes, archiver, archived).await;
        [
            (UserId::generate(), another),
            (archiver, archived),
            (UserId::generate(), AccountId::generate()),
        ]
    }

    fn details(
        kind: TransactionKind,
        account: AccountId,
        cents: i64,
        at: OffsetDateTime,
    ) -> TransactionDetails {
        TransactionDetails {
            account,
            amount: Amount::new(Decimal::new(cents, 2)).unwrap(),
            category: CategoryChoice::Default(DefaultCategory::read(kind, "other").unwrap()),
            occurred_at: at,
            note: None,
        }
    }

    /// An income of `other`.
    pub(crate) fn income(account: AccountId, cents: i64, at: OffsetDateTime) -> TransactionDetails {
        details(TransactionKind::Income, account, cents, at)
    }

    /// An expense of `other`.
    pub(crate) fn expense(
        account: AccountId,
        cents: i64,
        at: OffsetDateTime,
    ) -> TransactionDetails {
        details(TransactionKind::Expense, account, cents, at)
    }

    /// The transaction in a category of the person's own.
    pub(crate) fn own(
        details: TransactionDetails,
        id: CategoryId,
        kind: TransactionKind,
    ) -> TransactionDetails {
        let category = CategoryChoice::Own { id, kind };
        TransactionDetails {
            category,
            ..details
        }
    }

    /// The transaction as an app sends it for the first time, under an id made at the fakes' time.
    pub(crate) fn sending(
        fakes: &Fakes,
        user: UserId,
        details: TransactionDetails,
    ) -> RecordTransactionInput {
        let id = TransactionId::from_uuid(uuid_at(fakes.clock.now()));
        RecordTransactionInput {
            user,
            id,
            details,
            repeats_monthly: false,
        }
    }

    /// Records the transaction as its person would, at the fakes' time.
    pub(crate) async fn spend(
        fakes: &Fakes,
        user: UserId,
        details: TransactionDetails,
    ) -> TransactionRecorded {
        let input = sending(fakes, user, details);
        let made = fakes.record_transaction().execute(input).await;
        made.unwrap().into_record()
    }

    /// Records the transaction as its person would, and answers the repetition it starts.
    pub(crate) async fn repeating(
        fakes: &Fakes,
        user: UserId,
        details: TransactionDetails,
    ) -> Repetition {
        let input = RecordTransactionInput {
            repeats_monthly: true,
            ..sending(fakes, user, details)
        };
        fakes.record_transaction().execute(input).await.unwrap();
        repetitions_of(fakes, user).await.pop().unwrap()
    }

    pub(crate) async fn repetitions_of(fakes: &Fakes, user: UserId) -> Vec<Repetition> {
        fakes.list_repetitions().execute(user).await.unwrap()
    }

    /// Runs the job at the fakes' time: how many it recorded, and how many it passed over.
    pub(crate) async fn repeated(fakes: &Fakes) -> (u64, u64) {
        let run = fakes.record_repetitions().execute().await.unwrap();
        (run.transactions, run.passed_over)
    }

    /// The two ways an id reaches no repetition of the person asking: another person's, and one no
    /// one has.
    pub(crate) async fn repetitions_out_of_reach(fakes: &Fakes) -> [(UserId, RepetitionId); 2] {
        let owner = UserId::generate();
        let account = open(fakes, bank(owner, 0)).await.id;
        let theirs = repeating(fakes, owner, expense(account, 1, ago(1))).await;
        [
            (UserId::generate(), theirs.id),
            (UserId::generate(), RepetitionId::generate()),
        ]
    }

    /// An expense of `cents` in pesos at `Tienda`, read at that time.
    pub(crate) fn purchase(cents: i64, at: OffsetDateTime) -> ReadParts {
        ReadParts {
            kind: Some(ReadKind::Kind(TransactionKind::Expense)),
            amount: Some(Amount::new(Decimal::new(cents, 2)).unwrap()),
            currency: Some(Currency::COP),
            occurred_at: Some(at),
            merchant: Some(Merchant::parse("Tienda").unwrap()),
        }
    }

    /// The receipt that says `text`, read as `parts`.
    pub(crate) fn receipt(user: UserId, text: &str, parts: Option<ReadParts>) -> KeepReadingInput {
        KeepReadingInput {
            user,
            source: DraftSource::Receipt,
            text: vec![text.to_owned()],
            account: None,
            parts,
        }
    }

    /// Reads the receipt as its person would send it for the first time.
    pub(crate) async fn read(fakes: &Fakes, input: KeepReadingInput) -> Draft {
        match fakes.keep_reading().execute(input).await.unwrap() {
            Made::First(draft) => draft,
            Made::Repeat(_) => panic!("a draft waited already"),
        }
    }

    /// The first page of the drafts that wait for the person.
    pub(crate) async fn drafts_of(fakes: &Fakes, user: UserId) -> Vec<Draft> {
        let input = ListDraftsInput {
            user,
            limit: PageLimit::DEFAULT,
            after: None,
        };
        fakes.list_drafts().execute(input).await.unwrap().items
    }

    pub(crate) async fn confirm(
        fakes: &Fakes,
        draft: DraftId,
        transaction: RecordTransactionInput,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        let input = ConfirmDraftInput {
            user: transaction.user,
            draft,
            id: transaction.id,
            details: transaction.details,
        };
        fakes.confirm_draft().execute(input).await
    }

    /// Records the draft as `details`, under an id made at the fakes' time.
    pub(crate) async fn confirmed(
        fakes: &Fakes,
        user: UserId,
        draft: DraftId,
        details: TransactionDetails,
    ) -> TransactionRecorded {
        let made = confirm(fakes, draft, sending(fakes, user, details)).await;
        made.unwrap().into_record()
    }

    pub(crate) async fn discard(
        fakes: &Fakes,
        user: UserId,
        id: DraftId,
    ) -> Result<(), CapitalError> {
        let input = DiscardDraftInput { user, id };
        fakes.discard_draft().execute(input).await
    }

    /// The ways an id reaches no draft a person may act on: another person's, one they discarded, one
    /// they confirmed, and one no one has. No answer may tell them apart.
    pub(crate) async fn drafts_out_of_reach(fakes: &Fakes) -> Vec<(UserId, DraftId)> {
        let owner = UserId::generate();
        let parts = || Some(purchase(100, ago(1)));
        let theirs = read(fakes, receipt(owner, "theirs", parts())).await.id;
        let discarded = read(fakes, receipt(owner, "discarded", parts())).await.id;
        discard(fakes, owner, discarded).await.unwrap();
        let recorded = read(fakes, receipt(owner, "recorded", parts())).await.id;
        let account = open(fakes, bank(owner, 0)).await.id;
        confirmed(fakes, owner, recorded, expense(account, 100, ago(1))).await;
        vec![
            (UserId::generate(), theirs),
            (owner, discarded),
            (owner, recorded),
            (owner, DraftId::generate()),
        ]
    }

    /// The first page of every transaction of the person's.
    pub(crate) fn listing(user: UserId) -> ListTransactionsInput {
        ListTransactionsInput {
            user,
            month: None,
            kind: None,
            category: None,
            account: None,
            limit: PageLimit::DEFAULT,
            after: None,
        }
    }

    pub(crate) async fn transactions_of(fakes: &Fakes, user: UserId) -> Vec<Transaction> {
        let page = fakes.list_transactions().execute(listing(user)).await;
        page.unwrap().items
    }

    /// `cents` moved from one account to another, both in one currency.
    pub(crate) fn transfer(
        from: AccountId,
        to: AccountId,
        cents: i64,
        occurred_at: OffsetDateTime,
    ) -> NewTransfer {
        NewTransfer {
            accounts: TransferAccounts::new(from, to).unwrap(),
            sent: Amount::new(Decimal::new(cents, 2)).unwrap(),
            received: None,
            occurred_at,
            note: None,
        }
    }

    /// The transfer as an app sends it for the first time, under an id made at the fakes' time.
    pub(crate) fn sending_transfer(
        fakes: &Fakes,
        user: UserId,
        transfer: NewTransfer,
    ) -> RecordTransferInput {
        let id = TransferId::from_uuid(uuid_at(fakes.clock.now()));
        RecordTransferInput { user, id, transfer }
    }

    pub(crate) async fn transferred(
        fakes: &Fakes,
        user: UserId,
        transfer: NewTransfer,
    ) -> Transferred {
        let input = sending_transfer(fakes, user, transfer);
        let made = fakes.record_transfer().execute(input).await;
        made.unwrap().into_record()
    }

    /// The first page of the person's transfers.
    pub(crate) async fn transfers_of(fakes: &Fakes, user: UserId) -> Vec<Transfer> {
        let input = ListTransfersInput {
            user,
            account: None,
            limit: PageLimit::DEFAULT,
            after: None,
        };
        let page = fakes.list_transfers().execute(input).await;
        page.unwrap().items
    }

    /// The two ways an id reaches no transaction of the person asking: another person's, and one no
    /// one has.
    pub(crate) async fn transactions_out_of_reach(fakes: &Fakes) -> [(UserId, TransactionId); 2] {
        let owner = UserId::generate();
        let account = open(fakes, bank(owner, 0)).await.id;
        let theirs = spend(fakes, owner, income(account, 1, ago(1))).await;
        [
            (UserId::generate(), theirs.transaction.id),
            (UserId::generate(), TransactionId::generate()),
        ]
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
            id: InvestmentId::from_uuid(uuid_at(OffsetDateTime::UNIX_EPOCH)),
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
            id: InvestmentId::from_uuid(uuid_at(OffsetDateTime::UNIX_EPOCH)),
            name: name("CDT 90 días"),
            class: AssetClass::Bank,
            institution: Institution::Bancolombia,
            currency: Currency::COP,
            instrument: None,
        }
    }

    /// Creates the investment as its person would, at the fakes' time and under an id made then.
    pub(crate) async fn invest(fakes: &Fakes, input: CreateInvestmentInput) -> Investment {
        let id = InvestmentId::from_uuid(uuid_at(fakes.clock.now()));
        let input = CreateInvestmentInput { id, ..input };
        let made = fakes.create_investment().execute(input).await;
        made.unwrap().into_record()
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

    /// A new id of a movement, made at the fakes' time.
    pub(crate) fn movement_id(fakes: &Fakes) -> MovementId {
        MovementId::from_uuid(uuid_at(fakes.clock.now()))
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
            id: movement_id(fakes),
            movement,
            account: None,
        };
        let made = fakes.record_movement().execute(input).await;
        made.unwrap().into_record()
    }

    /// Records the movement with the money of `account`, in the investment's own currency.
    pub(crate) async fn record_with(
        fakes: &Fakes,
        user: UserId,
        investment: InvestmentId,
        movement: NewMovement,
        account: AccountId,
    ) -> Result<Recorded, CapitalError> {
        let input = RecordMovementInput {
            user,
            investment,
            id: movement_id(fakes),
            movement,
            account: Some(NamedAccount {
                id: account,
                amount: None,
            }),
        };
        let made = fakes.record_movement().execute(input).await;
        made.map(Made::into_record)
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
