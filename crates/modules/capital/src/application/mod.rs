//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod archive_account;
mod create_account;
mod list_accounts;
mod update_account;

pub use archive_account::{ArchiveAccount, ArchiveAccountInput};
pub use create_account::{CreateAccount, CreateAccountInput};
pub use list_accounts::ListAccounts;
pub use update_account::{UpdateAccount, UpdateAccountInput};

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Debug;

    use barras_kernel::{AppError, Currency, Institution, UserId};
    use rust_decimal::Decimal;

    use crate::application::CreateAccountInput;
    use crate::domain::account::Account;
    use crate::domain::account_kind::AccountKind;
    use crate::domain::account_name::AccountName;
    use crate::domain::balance::Balance;
    use crate::domain::errors::CapitalError;
    use crate::testing::Fakes;

    pub(crate) fn balance(cents: i64) -> Balance {
        Balance::new(Decimal::new(cents, 2)).unwrap()
    }

    pub(crate) fn name(text: &str) -> AccountName {
        AccountName::parse(text).unwrap()
    }

    /// A savings account at Bancolombia, in pesos, holding `cents`.
    pub(crate) fn bank(user: UserId, cents: i64) -> CreateAccountInput {
        CreateAccountInput {
            user,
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
            name: name("Billetera"),
            kind: AccountKind::Cash,
            institution: None,
            currency: Currency::USD,
            balance: balance(cents),
        }
    }

    /// Creates the account as its person would, at the fakes' time.
    pub(crate) async fn open(fakes: &Fakes, input: CreateAccountInput) -> Account {
        fakes.create_account().execute(input).await.unwrap()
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
