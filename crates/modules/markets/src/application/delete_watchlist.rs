//! `DeleteWatchlist`: a list goes, for good (BAR-53 spec §3.10; ADR-0056).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::MarketsError;
use crate::domain::watchlist::WatchlistId;
use crate::ports::WatchlistStore;

/// Deletes a list of the person's, whose id makes no other.
pub struct DeleteWatchlist {
    pub watchlists: Arc<dyn WatchlistStore>,
    pub clock: Arc<dyn Clock>,
}

impl DeleteWatchlist {
    pub async fn execute(&self, user: UserId, id: WatchlistId) -> Result<(), MarketsError> {
        self.watchlists.delete(user, id, self.clock.now()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::CreateWatchlistInput;
    use crate::application::tests::{Lists, assert_code};

    fn delete(lists: &Lists) -> DeleteWatchlist {
        DeleteWatchlist {
            watchlists: lists.store.clone(),
            clock: lists.clock.clone(),
        }
    }

    #[tokio::test]
    async fn a_list_goes_alone_and_its_id_stays_spent() {
        let lists = Lists::default();
        let user = UserId::generate();
        let gone = lists.made(user, "Uno", &[]).await;
        let kept = lists.made(user, "Dos", &[]).await;

        delete(&lists).execute(user, gone.id).await.unwrap();

        assert_eq!(lists.store.list(user).await.unwrap().lists, [kept]);
        assert_eq!(lists.store.claims.deleted(user, lists.clock.now()), 1);
        let again = CreateWatchlistInput {
            user,
            id: gone.id,
            details: gone.details,
        };
        assert_code(lists.create().execute(again).await, "RECORD_DELETED");
    }

    #[tokio::test]
    async fn a_list_of_nobody_or_of_another_person_is_not_found() {
        let lists = Lists::default();
        let owner = UserId::generate();
        let made = lists.made(owner, "Uno", &[]).await;
        for id in [made.id, WatchlistId::generate()] {
            let refused = delete(&lists).execute(UserId::generate(), id).await;
            assert_code(refused, "WATCHLIST_NOT_FOUND");
        }
        assert_eq!(lists.store.list(owner).await.unwrap().lists, [made]);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let lists = Lists::default();
        lists.store.outage.set(true);
        let refused = delete(&lists)
            .execute(UserId::generate(), WatchlistId::generate())
            .await;
        assert_code(refused, MarketsError::UNAVAILABLE);
    }
}
