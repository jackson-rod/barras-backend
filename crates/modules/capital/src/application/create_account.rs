//! `CreateAccount`: a new account of the signed-in person (BAR-22 spec §3.4, §3.18).

use std::sync::Arc;

use barras_kernel::{Clock, Currency, Institution, UserId};

use crate::domain::account::{Account, AccountId, NewAccount};
use crate::domain::account_kind::AccountKind;
use crate::domain::balance::Balance;
use crate::domain::claim::{Attempt, ClaimId, Made};
use crate::domain::content;
use crate::domain::errors::CapitalError;
use crate::domain::name::Name;
use crate::ports::AccountStore;

/// The account to create. Its institution and its balance fit its kind, and its currency is one a
/// person may pick: the boundary checks them, as fields of the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateAccountInput {
    pub user: UserId,
    /// The one the app gave it, the same on every try.
    pub id: AccountId,
    pub name: Name,
    pub kind: AccountKind,
    pub institution: Option<Institution>,
    pub currency: Currency,
    pub balance: Balance,
}

/// Creates an account once, however many times it is sent under its id, unless the person holds
/// `ACCOUNT_LIMIT` active accounts already, and answers it.
pub struct CreateAccount {
    pub accounts: Arc<dyn AccountStore>,
    pub clock: Arc<dyn Clock>,
}

impl CreateAccount {
    pub async fn execute(&self, input: CreateAccountInput) -> Result<Made<Account>, CapitalError> {
        let now = self.clock.now();
        let new = NewAccount {
            id: input.id,
            name: input.name,
            kind: input.kind,
            institution: input.institution,
            currency: input.currency,
            balance: input.balance,
        };
        let attempt = Attempt {
            id: input.id,
            sent: content::of_account(&new),
            judged: ClaimId::from_uuid(input.id.as_uuid())
                .may_be_new(now)
                .map(|()| new)
                .map_err(CapitalError::from),
        };
        self.accounts.create(input.user, attempt, now).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::UserId;
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::application::ArchiveAccountInput;
    use crate::application::tests::{
        accounts_of, assert_code, assert_unavailable, balance, bank, cash, close, open,
    };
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
            (input.currency, input.balance)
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

    async fn sent(
        fakes: &Fakes,
        input: &CreateAccountInput,
    ) -> Result<Made<Account>, CapitalError> {
        fakes.create_account().execute(input.clone()).await
    }

    #[tokio::test]
    async fn a_repeat_answers_the_account_as_it_is_now_past_the_limit_and_the_id_s_age() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let input = cash(user, 0);
        let Made::First(first) = sent(&fakes, &input).await.unwrap() else {
            panic!("the first try makes it");
        };
        assert_eq!(first.id, input.id);
        for _ in 1..ACCOUNT_LIMIT {
            open(&fakes, cash(user, 0)).await;
        }
        fakes.clock.advance(Duration::days(91));
        fakes
            .accounts
            .hold(first.id, Some(first.balance), balance(500));

        let repeat = sent(&fakes, &input).await.unwrap();

        let now = Account {
            balance: balance(500),
            opening_balance: Some(first.balance),
            ..first.clone()
        };
        assert_eq!(repeat, Made::Repeat(now));
        assert_eq!(accounts_of(&fakes, user).await.len(), ACCOUNT_LIMIT);

        fakes
            .accounts
            .hold(first.id, Some(first.balance), first.balance);
        close(&fakes, user, first.id).await;
        let Made::Repeat(archived) = sent(&fakes, &input).await.unwrap() else {
            panic!("a repeat");
        };
        assert_eq!((archived.id, archived.balance), (first.id, first.balance));
        assert_eq!(accounts_of(&fakes, user).await.len(), ACCOUNT_LIMIT - 1);
    }

    #[tokio::test]
    async fn an_id_that_is_taken_or_too_old_creates_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let input = bank(user, 100);
        sent(&fakes, &input).await.unwrap();
        let other = CreateAccountInput {
            balance: balance(101),
            ..input.clone()
        };
        let another_s = CreateAccountInput {
            user: UserId::generate(),
            ..input.clone()
        };
        for taken in [&other, &another_s] {
            let refused = sent(&fakes, taken).await;
            assert_code(refused, CapitalError::RECORD_ID_TAKEN);
        }
        // Its id is of the machine's clock, half a century after the fakes'.
        let ahead = CreateAccountInput {
            id: AccountId::generate(),
            ..input
        };
        let refused = sent(&fakes, &ahead).await;
        assert_code(refused, CapitalError::RECORD_ID_NOT_VALID);
        assert_eq!(accounts_of(&fakes, user).await.len(), 1);
        assert_eq!(accounts_of(&fakes, another_s.user).await, []);
    }
}
