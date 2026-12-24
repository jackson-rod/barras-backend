//! `UpdateAccount`: the name, the institution and the balance of an account (BAR-22 spec §3.4,
//! §3.18).

use std::sync::Arc;

use barras_kernel::{Clock, Institution, UserId};

use crate::domain::account::{Account, AccountChange, AccountId};
use crate::domain::balance::Balance;
use crate::domain::errors::CapitalError;
use crate::domain::name::Name;
use crate::ports::AccountStore;

/// The account and what it holds now. Its kind and its currency never change, so the input has
/// neither: the institution and the balance are judged against the kind the account was created
/// with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateAccountInput {
    pub user: UserId,
    pub id: AccountId,
    pub name: Name,
    pub institution: Option<Institution>,
    /// `None` leaves the balance as it is.
    pub balance: Option<Balance>,
}

/// Sets an active account of the person's to what the input holds, and answers it.
pub struct UpdateAccount {
    pub accounts: Arc<dyn AccountStore>,
    pub clock: Arc<dyn Clock>,
}

impl UpdateAccount {
    pub async fn execute(&self, input: UpdateAccountInput) -> Result<Account, CapitalError> {
        let change = AccountChange {
            name: input.name,
            institution: input.institution,
            balance: input.balance,
        };
        self.accounts
            .update(input.user, input.id, change, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::UserId;
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::application::tests::{
        assert_code, assert_unavailable, balance, bank, cash, name, open,
    };
    use crate::application::{ArchiveAccountInput, CreateAccountInput};
    use crate::domain::account_kind::AccountKind;
    use crate::testing::Fakes;

    fn change(account: &Account, user: UserId) -> UpdateAccountInput {
        UpdateAccountInput {
            user,
            id: account.id,
            name: name("Nómina"),
            institution: account.institution,
            balance: Some(balance(99)),
        }
    }

    #[tokio::test]
    async fn the_account_takes_the_change_at_the_clock_s_time() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await;
        fakes.clock.advance(Duration::minutes(3));
        let input = UpdateAccountInput {
            institution: Some(Institution::Nu),
            ..change(&account, user)
        };

        let updated = fakes.update_account().execute(input.clone()).await.unwrap();

        assert_eq!(
            (updated.name.clone(), updated.institution, updated.balance),
            (input.name, input.institution, balance(99))
        );
        let at = OffsetDateTime::UNIX_EPOCH + Duration::minutes(3);
        assert_eq!(
            (updated.created_at, updated.updated_at),
            (account.created_at, at)
        );
        let listed = fakes.list_accounts().execute(user).await.unwrap();
        assert_eq!(listed, [updated]);
    }

    #[tokio::test]
    async fn an_account_renamed_without_a_balance_keeps_what_its_transactions_left() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await;
        fakes
            .accounts
            .hold(account.id, Some(balance(100)), balance(-50));
        let input = UpdateAccountInput {
            balance: None,
            ..change(&account, user)
        };

        let updated = fakes.update_account().execute(input).await.unwrap();

        assert_eq!(updated.name, name("Nómina"));
        assert_eq!(
            (updated.opening_balance, updated.balance),
            (Some(balance(100)), balance(-50))
        );
    }

    #[tokio::test]
    async fn another_person_s_account_is_not_found() {
        let fakes = Fakes::default();
        let owner = UserId::generate();
        let account = open(&fakes, bank(owner, 0)).await;

        let updated = fakes
            .update_account()
            .execute(change(&account, UserId::generate()))
            .await;

        assert_code(updated, CapitalError::ACCOUNT_NOT_FOUND);
        let listed = fakes.list_accounts().execute(owner).await.unwrap();
        assert_eq!(listed, [account]);
    }

    #[tokio::test]
    async fn an_archived_account_is_not_found() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await;
        let archive = ArchiveAccountInput {
            user,
            id: account.id,
        };
        fakes.archive_account().execute(archive).await.unwrap();

        let updated = fakes.update_account().execute(change(&account, user)).await;

        assert_code(updated, CapitalError::ACCOUNT_NOT_FOUND);
    }

    #[tokio::test]
    async fn an_account_that_does_not_exist_is_not_found() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await;
        let input = UpdateAccountInput {
            id: AccountId::generate(),
            ..change(&account, user)
        };

        let updated = fakes.update_account().execute(input).await;

        assert_code(updated, CapitalError::ACCOUNT_NOT_FOUND);
    }

    #[tokio::test]
    async fn cash_given_an_institution_is_refused_and_kept() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, cash(user, 0)).await;
        let input = UpdateAccountInput {
            institution: Some(Institution::Nequi),
            ..change(&account, user)
        };

        let updated = fakes.update_account().execute(input).await;

        assert_code(updated, CapitalError::INSTITUTION_NOT_ALLOWED);
        let listed = fakes.list_accounts().execute(user).await.unwrap();
        assert_eq!(listed, [account]);
    }

    #[tokio::test]
    async fn a_bank_whose_institution_is_taken_away_is_refused() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await;
        let input = UpdateAccountInput {
            institution: None,
            ..change(&account, user)
        };

        let updated = fakes.update_account().execute(input).await;

        assert_code(updated, CapitalError::INSTITUTION_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn a_debt_is_corrected_in_a_card_and_refused_in_a_bank_which_is_kept() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let bank_account = open(&fakes, bank(user, 0)).await;
        let owed = CreateAccountInput {
            kind: AccountKind::CreditCard,
            ..bank(user, -500)
        };
        let card = open(&fakes, owed).await;
        assert_eq!(card.balance, balance(-500));
        let debt = |account: &Account| UpdateAccountInput {
            balance: Some(balance(-700)),
            ..change(account, user)
        };

        let updated = fakes.update_account().execute(debt(&card)).await.unwrap();
        let refused = fakes.update_account().execute(debt(&bank_account)).await;

        assert_eq!(updated.balance, balance(-700));
        assert_code(refused, CapitalError::BALANCE_NOT_ALLOWED);
        let listed = fakes.list_accounts().execute(user).await.unwrap();
        assert_eq!(listed, [bank_account, updated]);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await;
        fakes.accounts.outage.set(true);

        let updated = fakes.update_account().execute(change(&account, user)).await;

        assert_unavailable(updated);
    }
}
