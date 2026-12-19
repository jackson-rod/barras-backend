//! `ArchiveAccount`: an account the person no longer uses, kept for its history (BAR-22 spec §3.4,
//! §3.18).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::account::AccountId;
use crate::domain::errors::CapitalError;
use crate::ports::AccountStore;

/// The account to archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveAccountInput {
    pub user: UserId,
    pub id: AccountId,
}

/// Archives an active account of the person's whose balance is 0: it leaves the list and no
/// longer counts against `ACCOUNT_LIMIT`, and nothing can change it again.
pub struct ArchiveAccount {
    pub accounts: Arc<dyn AccountStore>,
    pub clock: Arc<dyn Clock>,
}

impl ArchiveAccount {
    pub async fn execute(&self, input: ArchiveAccountInput) -> Result<(), CapitalError> {
        self.accounts
            .archive(input.user, input.id, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::UserId;

    use super::*;

    use crate::application::tests::{assert_code, assert_unavailable, bank, cash, open};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn an_empty_account_leaves_the_list() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let archived = open(&fakes, cash(user, 0)).await;
        let kept = open(&fakes, bank(user, 100)).await;
        let input = ArchiveAccountInput {
            user,
            id: archived.id,
        };

        fakes.archive_account().execute(input).await.unwrap();

        let listed = fakes.list_accounts().execute(user).await.unwrap();
        assert_eq!(listed, [kept]);
    }

    #[tokio::test]
    async fn an_account_with_a_balance_is_refused_and_kept() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 1)).await;
        let input = ArchiveAccountInput {
            user,
            id: account.id,
        };

        let archived = fakes.archive_account().execute(input).await;

        assert_code(archived, CapitalError::ACCOUNT_NOT_EMPTY);
        let listed = fakes.list_accounts().execute(user).await.unwrap();
        assert_eq!(listed, [account]);
    }

    #[tokio::test]
    async fn another_person_s_account_is_not_found() {
        let fakes = Fakes::default();
        let owner = UserId::generate();
        let account = open(&fakes, cash(owner, 0)).await;
        let input = ArchiveAccountInput {
            user: UserId::generate(),
            id: account.id,
        };

        let archived = fakes.archive_account().execute(input).await;

        assert_code(archived, CapitalError::ACCOUNT_NOT_FOUND);
        let listed = fakes.list_accounts().execute(owner).await.unwrap();
        assert_eq!(listed, [account]);
    }

    #[tokio::test]
    async fn an_archived_account_is_not_found() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, cash(user, 0)).await;
        let input = ArchiveAccountInput {
            user,
            id: account.id,
        };
        fakes.archive_account().execute(input).await.unwrap();

        let again = fakes.archive_account().execute(input).await;

        assert_code(again, CapitalError::ACCOUNT_NOT_FOUND);
    }

    #[tokio::test]
    async fn an_account_that_does_not_exist_is_not_found() {
        let fakes = Fakes::default();
        let input = ArchiveAccountInput {
            user: UserId::generate(),
            id: AccountId::generate(),
        };

        let archived = fakes.archive_account().execute(input).await;

        assert_code(archived, CapitalError::ACCOUNT_NOT_FOUND);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, cash(user, 0)).await;
        fakes.accounts.outage.set(true);
        let input = ArchiveAccountInput {
            user,
            id: account.id,
        };

        assert_unavailable(fakes.archive_account().execute(input).await);
    }
}
