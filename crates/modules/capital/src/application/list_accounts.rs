//! `ListAccounts`: the accounts of the signed-in person (BAR-22 spec §3.4, §3.18).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::account::Account;
use crate::domain::errors::CapitalError;
use crate::ports::AccountStore;

/// Reads the person's active accounts, oldest first, in one query: at most `ACCOUNT_LIMIT`, so
/// with no cursor.
pub struct ListAccounts {
    pub accounts: Arc<dyn AccountStore>,
}

impl ListAccounts {
    pub async fn execute(&self, user: UserId) -> Result<Vec<Account>, CapitalError> {
        self.accounts.list(user).await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::ArchiveAccountInput;
    use crate::application::tests::{assert_unavailable, bank, cash, open};
    use crate::domain::account::AccountId;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn it_holds_the_person_s_active_accounts_alone_oldest_first() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.clock.advance(Duration::hours(2));
        let newest = open(&fakes, bank(user, 100)).await;
        fakes.clock.advance(Duration::hours(-2));
        let oldest = open(&fakes, cash(user, 0)).await;
        fakes.clock.advance(Duration::hours(1));
        let archived = open(&fakes, cash(user, 0)).await;
        open(&fakes, bank(UserId::generate(), 100)).await;
        let archive = ArchiveAccountInput {
            user,
            id: archived.id,
        };
        fakes.archive_account().execute(archive).await.unwrap();

        let accounts = fakes.list_accounts().execute(user).await.unwrap();

        assert_eq!(accounts, [oldest, newest]);
    }

    #[tokio::test]
    async fn accounts_created_at_the_same_time_come_in_the_order_of_their_ids() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let mut ids: Vec<AccountId> = Vec::new();
        for _ in 0..3 {
            ids.push(open(&fakes, cash(user, 0)).await.id);
        }
        ids.sort();

        let accounts = fakes.list_accounts().execute(user).await.unwrap();

        let listed: Vec<AccountId> = accounts.iter().map(|account| account.id).collect();
        assert_eq!(listed, ids);
    }

    #[tokio::test]
    async fn a_person_with_no_account_has_an_empty_list() {
        let fakes = Fakes::default();
        let accounts = fakes.list_accounts().execute(UserId::generate()).await;
        assert_eq!(accounts.unwrap(), []);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.accounts.outage.set(true);
        assert_unavailable(fakes.list_accounts().execute(UserId::generate()).await);
    }
}
