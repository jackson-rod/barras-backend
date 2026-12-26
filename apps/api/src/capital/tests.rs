use barras_capital::application::{
    ArchiveAccountInput, ArchiveCategoryInput, ArchiveInvestmentInput, ChangeRepetitionInput,
    ConfirmDraftInput, CreateAccountInput, CreateCategoryInput, CreateInvestmentInput,
    DeleteMovementInput, DeleteTransactionInput, DeleteTransferInput, DiscardDraftInput,
    EditTransactionInput, ExpireDrafts, GetDraftInput, GetMonthInput, KeepReadingInput,
    ListDraftsInput, ListMovementsInput, ListTransactionsInput, ListTransfersInput,
    ReadReceiptInput, RecordMovementInput, RecordTransactionInput, RecordTransferInput,
    RenameCategoryInput, StopRepetitionInput, UpdateAccountInput, UpdateInvestmentInput,
};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::balance::Balance;
use barras_capital::domain::category_choice::{CategoryChoice, CategoryFilter, DefaultCategory};
use barras_capital::domain::movement::{MovementFigures, NewMovement};
use barras_capital::domain::movement_kind::MovementKind;
use barras_capital::domain::quantity::UnitPrice;
use barras_capital::domain::repetition::RepetitionDay;
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_capital::domain::transfer::TransferAccounts;
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{
    AppError, Currency, Entitlements, ExpenseCategory, Institution, Money, Month, PageLimit,
};
use barras_settings::domain::expense_kind::ExpenseKind;

use super::*;

fn name() -> Name {
    Name::parse("Billetera").unwrap()
}

fn zero() -> Balance {
    Balance::new(Money::parse_amount("0").unwrap()).unwrap()
}

#[track_caller]
fn assert_unavailable<T: fmt::Debug>(answer: Result<T, CapitalError>) {
    assert_eq!(answer.unwrap_err().code(), CapitalError::UNAVAILABLE);
}

// Each use case reaches a different method of its store, so each method answers unavailable.
#[tokio::test]
async fn every_offline_use_case_of_accounts_answers_unavailable() {
    let use_cases = CapitalPorts::offline().use_cases();
    let user = UserId::generate();
    let id = AccountId::generate();

    assert_unavailable(use_cases.list_accounts.execute(user).await);
    assert_unavailable(
        use_cases
            .create_account
            .execute(CreateAccountInput {
                user,
                id,
                name: name(),
                kind: AccountKind::Cash,
                institution: None,
                currency: Currency::USD,
                balance: zero(),
            })
            .await,
    );
    assert_unavailable(
        use_cases
            .update_account
            .execute(UpdateAccountInput {
                user,
                id,
                name: name(),
                institution: None,
                balance: Some(zero()),
            })
            .await,
    );
    assert_unavailable(
        use_cases
            .archive_account
            .execute(ArchiveAccountInput { user, id })
            .await,
    );
}

// Onboarding's kinds of fixed expense and the categories of expenses are two lists of two crates, and
// a first budget starts from the first by reading its codes as the second's (BAR-43 spec §3.4).
#[test]
fn every_expense_kind_of_onboarding_is_a_category_of_expenses() {
    for kind in ExpenseKind::ALL {
        let category = fixed_code::read::<ExpenseCategory>(kind.code());
        assert!(category.is_ok(), "{kind:?}");
    }
}

#[tokio::test]
async fn every_offline_use_case_of_categories_answers_unavailable() {
    let use_cases = CapitalPorts::offline().use_cases();
    let user = UserId::generate();
    let id = CategoryId::generate();

    assert_unavailable(use_cases.list_categories.execute(user).await);
    let create = CreateCategoryInput {
        user,
        kind: TransactionKind::Expense,
        name: name(),
    };
    assert_unavailable(use_cases.create_category.execute(create).await);
    let rename = RenameCategoryInput {
        user,
        id,
        name: name(),
    };
    assert_unavailable(use_cases.rename_category.execute(rename).await);
    let archive = ArchiveCategoryInput { user, id };
    assert_unavailable(use_cases.archive_category.execute(archive).await);
}

#[tokio::test]
async fn every_offline_use_case_of_transactions_answers_unavailable_and_so_do_the_zones() {
    let ports = CapitalPorts::offline();
    let user = UserId::generate();
    assert_unavailable(ports.zones.of(user).await);
    let use_cases = ports.use_cases().transactions;
    let id = TransactionId::generate();
    let details = TransactionDetails {
        account: AccountId::generate(),
        amount: Amount::new(Money::parse_amount("1").unwrap()).unwrap(),
        category: CategoryChoice::Default(DefaultCategory::Expense(ExpenseCategory::Other)),
        occurred_at: OffsetDateTime::now_utc() - time::Duration::HOUR,
        note: None,
    };

    let list = ListTransactionsInput {
        user,
        month: None,
        kind: None,
        category: None,
        account: None,
        limit: PageLimit::DEFAULT,
        after: None,
    };
    assert_unavailable(use_cases.list.execute(list).await);
    let record = RecordTransactionInput {
        user,
        id: TransactionId::generate(),
        details: details.clone(),
        repeats_monthly: true,
    };
    assert_unavailable(use_cases.record.execute(record).await);
    let edit = EditTransactionInput { user, id, details };
    assert_unavailable(use_cases.edit.execute(edit).await);
    let delete = DeleteTransactionInput { user, id };
    assert_unavailable(use_cases.delete.execute(delete).await);
}

// The zone is asked for before the sums, so the store is asked by itself too.
#[tokio::test]
async fn an_offline_month_answers_unavailable_from_its_store_and_as_a_whole() {
    let ports = CapitalPorts::offline();
    let user = UserId::generate();
    let now = OffsetDateTime::now_utc();
    let month = Month::of(now.date());

    let days = DaysInZone::of_month(month, TimeZone::DEFAULT);
    assert_unavailable(ports.flows.sums(user, &days).await);
    assert_unavailable(ports.flows.day_in(&TimeZone::DEFAULT, now).await);
    let input = GetMonthInput {
        user,
        month,
        entitlements: Entitlements::lite(),
    };
    assert_unavailable(ports.use_cases().get_month.execute(input).await);
}

#[tokio::test]
async fn every_offline_use_case_of_transfers_answers_unavailable() {
    let use_cases = CapitalPorts::offline().use_cases().transfers;
    let user = UserId::generate();

    let list = ListTransfersInput {
        user,
        account: None,
        limit: PageLimit::DEFAULT,
        after: None,
    };
    assert_unavailable(use_cases.list.execute(list).await);
    let accounts = TransferAccounts::new(AccountId::generate(), AccountId::generate());
    let transfer = NewTransfer {
        accounts: accounts.unwrap(),
        sent: Amount::new(Money::parse_amount("1").unwrap()).unwrap(),
        received: None,
        occurred_at: OffsetDateTime::now_utc() - time::Duration::HOUR,
        note: None,
    };
    let id = TransferId::generate();
    let record = RecordTransferInput { user, id, transfer };
    assert_unavailable(use_cases.record.execute(record).await);
    let delete = DeleteTransferInput { user, id };
    assert_unavailable(use_cases.delete.execute(delete).await);
}

// A change reads the list before its own step, and the job's two have no use case here, so the store
// is asked for those by itself.
#[tokio::test]
async fn every_offline_use_case_of_repetitions_answers_unavailable() {
    let ports = CapitalPorts::offline();
    let store = Arc::clone(&ports.repetitions);
    let use_cases = ports.use_cases().repetitions;
    let (user, id) = (UserId::generate(), RepetitionId::generate());
    let now = OffsetDateTime::now_utc();
    let details = RepetitionDetails {
        account: AccountId::generate(),
        amount: Amount::new(Money::parse_amount("1").unwrap()).unwrap(),
        category: CategoryChoice::Default(DefaultCategory::Expense(ExpenseCategory::Other)),
        note: None,
        day: RepetitionDay::new(1).unwrap(),
    };

    assert_unavailable(use_cases.list.execute(user).await);
    let change = ChangeRepetitionInput {
        user,
        id,
        account: details.account,
        amount: details.amount,
        category: CategoryFilter::code(None, "other").unwrap(),
        note: None,
        day: details.day,
    };
    assert_unavailable(use_cases.change.execute(change).await);
    let stop = StopRepetitionInput { user, id };
    assert_unavailable(use_cases.stop.execute(stop).await);
    assert_unavailable(store.change(user, id, details, now).await);
    assert_unavailable(store.due(now, None).await);
    let due = DueRepetition { user, id };
    let recorded = store.record_next(due, TransactionId::generate(), now);
    assert_unavailable(recorded.await);
}

#[tokio::test]
async fn every_offline_use_case_of_drafts_answers_unavailable() {
    let ports = CapitalPorts::offline();
    let expire = ExpireDrafts {
        drafts: Arc::clone(&ports.drafts),
        clock: Arc::clone(&ports.clock),
    };
    assert_unavailable(expire.execute().await);
    let use_cases = ports.use_cases().drafts;
    let user = UserId::generate();
    let id = DraftId::generate();

    let receipt = ReadReceiptInput {
        user,
        account: None,
        lines: Vec::new(),
    };
    let read = use_cases.read_receipt;
    assert_unavailable(read.execute(receipt).await);
    // The store behind the limit.
    let keep = KeepReadingInput {
        user,
        source: DraftSource::Receipt,
        text: Vec::new(),
        account: None,
        parts: None,
    };
    assert_unavailable(read.keep.execute(keep).await);
    let list = ListDraftsInput {
        user,
        limit: PageLimit::DEFAULT,
        after: None,
    };
    assert_unavailable(use_cases.list.execute(list).await);
    assert_unavailable(use_cases.get.execute(GetDraftInput { user, id }).await);
    let category = DefaultCategory::read(TransactionKind::Expense, "groceries").unwrap();
    let confirm = ConfirmDraftInput {
        user,
        draft: id,
        id: TransactionId::generate(),
        details: TransactionDetails {
            account: AccountId::generate(),
            amount: Amount::new(Money::parse_amount("1").unwrap()).unwrap(),
            category: CategoryChoice::Default(category),
            occurred_at: OffsetDateTime::now_utc() - time::Duration::HOUR,
            note: None,
        },
    };
    assert_unavailable(use_cases.confirm.execute(confirm).await);
    let discard = DiscardDraftInput { user, id };
    assert_unavailable(use_cases.discard.execute(discard).await);
}

#[tokio::test]
async fn every_offline_use_case_of_investments_answers_unavailable() {
    let use_cases = CapitalPorts::offline().use_cases();
    let user = UserId::generate();
    let id = InvestmentId::generate();

    assert_unavailable(use_cases.list_investments.execute(user).await);
    assert_unavailable(
        use_cases
            .create_investment
            .execute(CreateInvestmentInput {
                user,
                id,
                name: name(),
                class: AssetClass::Crypto,
                institution: Institution::Binance,
                currency: Currency::USD,
                instrument: None,
            })
            .await,
    );
    assert_unavailable(
        use_cases
            .update_investment
            .execute(UpdateInvestmentInput {
                user,
                id,
                name: name(),
                institution: Institution::Binance,
                instrument: None,
            })
            .await,
    );
    assert_unavailable(
        use_cases
            .archive_investment
            .execute(ArchiveInvestmentInput { user, id })
            .await,
    );
}

#[tokio::test]
async fn every_offline_use_case_of_movements_answers_unavailable() {
    let use_cases = CapitalPorts::offline().use_cases();
    let user = UserId::generate();
    let investment = InvestmentId::generate();
    let figures = MovementFigures::Price {
        unit_price: UnitPrice::ONE,
    };
    let an_hour_ago = OffsetDateTime::now_utc() - time::Duration::HOUR;

    assert_unavailable(
        use_cases
            .record_movement
            .execute(RecordMovementInput {
                user,
                investment,
                id: MovementId::generate(),
                movement: NewMovement::new(MovementKind::PriceUpdate, an_hour_ago, figures)
                    .unwrap(),
                account: None,
            })
            .await,
    );
    assert_unavailable(
        use_cases
            .delete_movement
            .execute(DeleteMovementInput {
                user,
                investment,
                movement: MovementId::generate(),
            })
            .await,
    );
    assert_unavailable(
        use_cases
            .list_movements
            .execute(ListMovementsInput {
                user,
                investment,
                limit: PageLimit::DEFAULT,
                after: None,
            })
            .await,
    );
}

// Home reads its store and its rates at once, so each is asked by itself too: one that answered
// would hide behind the other's failure.
#[tokio::test]
async fn offline_home_answers_unavailable_from_its_store_and_from_its_rates() {
    let ports = CapitalPorts::offline();
    let user = UserId::generate();
    let today = OffsetDateTime::now_utc().date();

    assert_unavailable(ports.dashboard.read(user, Periods::before(today)).await);
    assert_unavailable(ports.rates.in_force(&[today]).await);
    assert_unavailable(ports.use_cases().get_dashboard.execute(user).await);
}

// What is stored is read before its prices, so the prices are asked by themselves.
#[tokio::test]
async fn the_offline_prices_answer_unavailable() {
    assert_unavailable(CapitalPorts::offline().prices.in_force(&[], &[]).await);
}

// The stores answer unavailable before the catalog is reached, so the catalog is asked by itself,
// and through a use case that names an instrument, which asks it first.
#[tokio::test]
async fn the_offline_catalog_answers_unavailable() {
    let ports = CapitalPorts::offline();
    let instrument = InstrumentId::generate();

    assert_unavailable(ports.catalog.listed(instrument).await);
    assert_unavailable(
        ports
            .use_cases()
            .create_investment
            .execute(CreateInvestmentInput {
                user: UserId::generate(),
                id: InvestmentId::generate(),
                name: name(),
                class: AssetClass::Crypto,
                institution: Institution::Binance,
                currency: Currency::USD,
                instrument: Some(instrument),
            })
            .await,
    );
}

#[test]
fn the_offline_failure_says_that_nothing_is_wired() {
    let failure = unavailable();

    assert_eq!(
        failure.source().map(ToString::to_string).as_deref(),
        Some("capital is not wired: this app serves no requests")
    );
}
