use barras_capital::application::{ArchiveAccountInput, CreateAccountInput, UpdateAccountInput};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::account_name::AccountName;
use barras_capital::domain::balance::Balance;
use barras_kernel::{AppError, Currency, Money};

use super::*;

fn name() -> AccountName {
    AccountName::parse("Billetera").unwrap()
}

fn zero() -> Balance {
    Balance::new(Money::parse_amount("0").unwrap()).unwrap()
}

#[track_caller]
fn assert_unavailable<T: fmt::Debug>(answer: Result<T, CapitalError>) {
    assert_eq!(answer.unwrap_err().code(), CapitalError::UNAVAILABLE);
}

// Each use case reaches a different method of the store, so each method answers unavailable.
#[tokio::test]
async fn every_offline_use_case_answers_unavailable() {
    let use_cases = CapitalPorts::offline().use_cases();
    let user = UserId::generate();
    let id = AccountId::generate();

    assert_unavailable(use_cases.list_accounts.execute(user).await);
    assert_unavailable(
        use_cases
            .create_account
            .execute(CreateAccountInput {
                user,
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
                balance: zero(),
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

#[test]
fn the_offline_failure_says_that_nothing_is_wired() {
    let failure = unavailable();

    assert_eq!(
        failure.source().map(ToString::to_string).as_deref(),
        Some("capital is not wired: this app serves no requests")
    );
}
