//! `EditWatchlist`: another name and other instruments for a list (BAR-53 spec §3.10; BAR-57 plan
//! R2).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::MarketsError;
use crate::domain::watchlist::{Watchlist, WatchlistDetails, WatchlistId};
use crate::ports::WatchlistStore;

/// The list and all it is to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditWatchlistInput {
    pub user: UserId,
    pub id: WatchlistId,
    pub details: WatchlistDetails,
}

/// Changes a list of the person's, whole, and answers it.
pub struct EditWatchlist {
    pub watchlists: Arc<dyn WatchlistStore>,
    pub clock: Arc<dyn Clock>,
}

impl EditWatchlist {
    pub async fn execute(&self, input: EditWatchlistInput) -> Result<Watchlist, MarketsError> {
        let EditWatchlistInput { user, id, details } = input;
        let list = Watchlist { id, details };
        self.watchlists.edit(user, list, self.clock.now()).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::InstrumentId;

    use super::*;
    use crate::application::tests::{Lists, assert_code, details};

    fn edit(lists: &Lists) -> EditWatchlist {
        EditWatchlist {
            watchlists: lists.store.clone(),
            clock: lists.clock.clone(),
        }
    }

    #[tokio::test]
    async fn the_name_and_the_instruments_are_replaced_whole() {
        let lists = Lists::default();
        let [bitcoin, ecopetrol, gone] = lists.instruments;
        let user = UserId::generate();
        let made = lists.made(user, "Uno", &[bitcoin, gone]).await;
        let input = EditWatchlistInput {
            user,
            id: made.id,
            details: details("Dos", &[gone, ecopetrol]),
        };

        let edited = edit(&lists).execute(input.clone()).await.unwrap();

        assert_eq!((edited.id, &edited.details), (made.id, &input.details));
        assert_eq!(lists.store.list(user).await.unwrap().lists, [edited]);
    }

    #[tokio::test]
    async fn a_list_of_nobody_or_of_another_person_is_not_found() {
        let lists = Lists::default();
        let made = lists.made(UserId::generate(), "Uno", &[]).await;
        for id in [made.id, WatchlistId::generate()] {
            let input = EditWatchlistInput {
                user: UserId::generate(),
                id,
                details: details("Dos", &[]),
            };
            let refused = edit(&lists).execute(input).await;
            assert_code(refused, "WATCHLIST_NOT_FOUND");
        }
    }

    #[tokio::test]
    async fn an_instrument_that_does_not_exist_changes_nothing() {
        let lists = Lists::default();
        let user = UserId::generate();
        let made = lists.made(user, "Uno", &lists.instruments).await;
        let input = EditWatchlistInput {
            user,
            id: made.id,
            details: details("Dos", &[InstrumentId::generate()]),
        };
        assert_code(edit(&lists).execute(input).await, "INSTRUMENT_NOT_FOUND");
        assert_eq!(lists.store.list(user).await.unwrap().lists, [made]);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let lists = Lists::default();
        lists.store.outage.set(true);
        let input = EditWatchlistInput {
            user: UserId::generate(),
            id: WatchlistId::generate(),
            details: details("Dos", &[]),
        };
        let refused = edit(&lists).execute(input).await;
        assert_code(refused, MarketsError::UNAVAILABLE);
    }
}
