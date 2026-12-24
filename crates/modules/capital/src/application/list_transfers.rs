//! `ListTransfers`: the money a person moved between their accounts, newest first, a page at a time
//! (BAR-114 plan R4).

use std::sync::Arc;

use barras_kernel::{Page, PageLimit, UserId};

use crate::domain::account::AccountId;
use crate::domain::errors::CapitalError;
use crate::domain::transfer::{Transfer, TransferKey};
use crate::ports::TransferStore;

/// What to list, how many, and the last one of the page before, which the boundary decodes from its
/// cursor. Without an account, the list holds every transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListTransfersInput {
    pub user: UserId,
    pub account: Option<AccountId>,
    pub limit: PageLimit,
    pub after: Option<TransferKey>,
}

/// Reads a page of the person's transfers, those of archived accounts included.
pub struct ListTransfers {
    pub transfers: Arc<dyn TransferStore>,
}

impl ListTransfers {
    pub async fn execute(&self, input: ListTransfersInput) -> Result<Page<Transfer>, CapitalError> {
        self.transfers
            .list(input.user, input.account, input.limit, input.after)
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::cmp::Reverse;

    use super::*;

    use crate::application::tests::{
        accounts_out_of_reach, ago, assert_code, assert_unavailable, bank, close, open, transfer,
        transferred,
    };
    use crate::testing::Fakes;

    fn listing(user: UserId, account: Option<AccountId>) -> ListTransfersInput {
        ListTransfersInput {
            user,
            account,
            limit: PageLimit::new(2).unwrap(),
            after: None,
        }
    }

    /// Every page of the list, one after another.
    async fn listed(fakes: &Fakes, mut input: ListTransfersInput) -> Vec<Transfer> {
        let mut given = Vec::new();
        loop {
            let page = fakes.list_transfers().execute(input).await.unwrap();
            given.extend(page.items);
            let Some(next) = page.next else {
                return given;
            };
            input.after = Some(TransferKey::decode(next.as_str()).unwrap());
        }
    }

    #[tokio::test]
    async fn the_pages_hold_each_once_newest_first_and_an_account_keeps_those_of_either_side() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let one = open(&fakes, bank(user, 0)).await.id;
        let two = open(&fakes, bank(user, 0)).await.id;
        let three = open(&fakes, bank(user, 0)).await.id;
        let mut expected = Vec::new();
        for (from, to, days) in [
            (one, two, 2),
            (two, one, 1),
            (two, three, 2),
            (three, two, 2),
        ] {
            let done = transferred(&fakes, user, transfer(from, to, 1, ago(days))).await;
            expected.push(done.transfer);
        }
        // Archived since, and its transfers theirs still.
        close(&fakes, user, one).await;
        expected.sort_by_key(|one| Reverse(TransferKey::of(one)));

        assert_eq!(listed(&fakes, listing(user, None)).await, expected);
        expected.retain(|kept| kept.money.accounts.ids().contains(&one));
        assert_eq!(expected.len(), 2);
        assert_eq!(listed(&fakes, listing(user, Some(one))).await, expected);
    }

    #[tokio::test]
    async fn an_account_that_was_never_the_person_s_is_not_found() {
        let fakes = Fakes::default();
        let [(another, theirs), (archiver, archived), (someone, none)] =
            accounts_out_of_reach(&fakes).await;
        for (user, account) in [(another, theirs), (someone, none)] {
            let input = listing(user, Some(account));
            let refused = fakes.list_transfers().execute(input).await;
            assert_code(refused, CapitalError::ACCOUNT_NOT_FOUND);
        }
        let own = listed(&fakes, listing(archiver, Some(archived))).await;
        assert_eq!(own, []);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.transfers.outage.set(true);
        let input = listing(UserId::generate(), None);
        assert_unavailable(fakes.list_transfers().execute(input).await);
    }
}
