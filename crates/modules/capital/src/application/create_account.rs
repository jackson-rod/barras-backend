//! `CreateAccount`: a new account of the signed-in person (BAR-22 spec §3.4, §3.18).

use std::sync::Arc;

use barras_kernel::{Clock, Currency, Institution, UserId};

use crate::domain::account::{Account, AccountId, NewAccount};
use crate::domain::account_kind::AccountKind;
use crate::domain::balance::EnteredBalance;
use crate::domain::errors::CapitalError;
use crate::domain::name::Name;
use crate::ports::AccountStore;

/// The account to create. Its institution fits its kind, and its currency is one a person may
/// pick: the boundary checks both, as fields of the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateAccountInput {
    pub user: UserId,
    pub name: Name,
    pub kind: AccountKind,
    pub institution: Option<Institution>,
    pub currency: Currency,
    pub balance: EnteredBalance,
}

/// Creates an account under a new id, unless the person holds `ACCOUNT_LIMIT` active accounts
/// already, and answers it.
pub struct CreateAccount {
    pub accounts: Arc<dyn AccountStore>,
    pub clock: Arc<dyn Clock>,
}

impl CreateAccount {
    pub async fn execute(&self, input: CreateAccountInput) -> Result<Account, CapitalError> {
        let new = NewAccount {
            id: AccountId::generate(),
            name: input.name,
            kind: input.kind,
            institution: input.institution,
            currency: input.currency,
            balance: input.balance,
        };
        self.accounts
            .create(input.user, new, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::UserId;
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::application::ArchiveAccountInput;
    use crate::application::tests::{assert_code, assert_unavailable, bank, cash, open};
    use crate::domain::limits::{ACCOUNT_LIMIT, ACCOUNT_TOTAL_LIMIT};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn the_account_is_created_at_the_clock_s_time_and_listed() {
        let fakes = Fakes::default();
        fakes.clock.advance(Duration::minutes(5));
        let user = UserId::generate();
        let input = bank(user, 150_000);

        let account = open(&fakes, input.clone()).await;

        let at = OffsetDateTime::UNIX_EPOCH + Duration::minutes(5);
        assert_eq!(
            (account.name, account.kind, account.institution),
            (input.name, input.kind, input.institution)
        );
        assert_eq!(
            (account.currency, account.balance),
            (input.currency, input.balance.into())
        );
        assert_eq!((account.created_at, account.updated_at), (at, at));
        let listed = fakes.list_accounts().execute(user).await.unwrap();
        assert_eq!(
            listed.iter().map(|listed| listed.id).collect::<Vec<_>>(),
            [account.id]
        );
    }

    #[tokio::test]
    async fn each_account_gets_an_id_of_its_own() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let first = open(&fakes, cash(user, 0)).await;
        let second = open(&fakes, cash(user, 0)).await;
        assert_ne!(first.id, second.id);
    }

    #[tokio::test]
    async fn the_51st_active_account_is_refused() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        for _ in 0..ACCOUNT_LIMIT {
            open(&fakes, cash(user, 0)).await;
        }

        let refused = fakes.create_account().execute(cash(user, 0)).await;

        assert_code(refused, CapitalError::ACCOUNT_LIMIT_REACHED);
        open(&fakes, cash(UserId::generate(), 0)).await;
    }

    #[tokio::test]
    async fn an_archived_account_leaves_room_for_another() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let mut last = open(&fakes, cash(user, 0)).await;
        for _ in 1..ACCOUNT_LIMIT {
            last = open(&fakes, cash(user, 0)).await;
        }
        let archive = ArchiveAccountInput { user, id: last.id };
        fakes.archive_account().execute(archive).await.unwrap();

        let created = fakes.create_account().execute(cash(user, 0)).await;

        assert!(created.is_ok());
    }

    #[tokio::test]
    async fn the_201st_account_is_refused_though_every_other_is_archived() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        for _ in 0..ACCOUNT_TOTAL_LIMIT {
            let id = open(&fakes, cash(user, 0)).await.id;
            let archive = ArchiveAccountInput { user, id };
            fakes.archive_account().execute(archive).await.unwrap();
        }

        let refused = fakes.create_account().execute(cash(user, 0)).await;

        assert_code(refused, CapitalError::ACCOUNT_LIMIT_REACHED);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.accounts.outage.set(true);
        let created = fakes
            .create_account()
            .execute(cash(UserId::generate(), 0))
            .await;
        assert_unavailable(created);
    }
}
