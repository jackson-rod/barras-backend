//! `CreateWatchlist`: a list that a person names and fills (BAR-53 spec §3.10; BAR-57 plan R2, R5).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::claim::{Attempt, Made, may_be_new};
use crate::domain::errors::MarketsError;
use crate::domain::watchlist::{Watchlist, WatchlistDetails, WatchlistId};
use crate::ports::WatchlistStore;

/// The list to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateWatchlistInput {
    pub user: UserId,
    /// The one the app gave it, the same on every try.
    pub id: WatchlistId,
    pub details: WatchlistDetails,
}

/// Makes a list of the person's once, however many times it is sent under its id, and answers it as
/// it is now.
pub struct CreateWatchlist {
    pub watchlists: Arc<dyn WatchlistStore>,
    pub clock: Arc<dyn Clock>,
}

impl CreateWatchlist {
    pub async fn execute(
        &self,
        input: CreateWatchlistInput,
    ) -> Result<Made<Watchlist>, MarketsError> {
        let CreateWatchlistInput { user, id, details } = input;
        let now = self.clock.now();
        let attempt = Attempt {
            id,
            sent: details.content(),
            // For the store to refuse with, once it knows that no earlier try made the list.
            judged: may_be_new(id, now).map(|()| details),
        };
        self.watchlists.create(user, attempt, now).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::claim::DELETED_LIMIT;
    use barras_kernel::{InstrumentId, uuid_at};
    use time::Duration;

    use super::*;
    use crate::application::tests::{Lists, assert_code, details};

    fn input(lists: &Lists, user: UserId) -> CreateWatchlistInput {
        CreateWatchlistInput {
            user,
            id: WatchlistId::from_uuid(uuid_at(lists.clock.now())),
            details: details("Mis criptos", &lists.instruments),
        }
    }

    #[tokio::test]
    async fn a_list_is_made_as_sent_with_a_delisted_instrument_too() {
        let lists = Lists::default();
        let input = input(&lists, UserId::generate());
        let made = lists.create().execute(input.clone()).await.unwrap();
        let expected = Watchlist {
            id: input.id,
            details: input.details,
        };
        assert_eq!(made, Made::First(expected));
    }

    #[tokio::test]
    async fn a_repeat_answers_the_list_as_it_is_now_whatever_refuses_a_first_try() {
        let lists = Lists::default();
        let user = UserId::generate();
        let input = input(&lists, user);
        lists.create().execute(input.clone()).await.unwrap();
        for _ in 1..10 {
            lists.made(user, "Otra", &[]).await;
        }
        let edited = Watchlist {
            id: input.id,
            details: details("Renombrada", &[]),
        };
        let now = lists.clock.now();
        lists.store.edit(user, edited.clone(), now).await.unwrap();
        // The id is too old by now, and the person has as many lists as they may.
        lists.clock.advance(Duration::days(100));

        let repeat = lists.create().execute(input.clone()).await.unwrap();

        assert_eq!(repeat, Made::Repeat(edited));
        let other = CreateWatchlistInput {
            details: details("Otra", &[]),
            ..input.clone()
        };
        let another = CreateWatchlistInput {
            user: UserId::generate(),
            ..input
        };
        for taken in [other, another] {
            assert_code(lists.create().execute(taken).await, "RECORD_ID_TAKEN");
        }
    }

    #[tokio::test]
    async fn an_id_of_more_than_90_days_is_refused() {
        let lists = Lists::default();
        let input = input(&lists, UserId::generate());
        lists.clock.advance(Duration::days(91));
        assert_code(lists.create().execute(input).await, "VALIDATION_FAILED");
    }

    #[tokio::test]
    async fn the_11th_list_is_refused_and_claims_nothing() {
        let lists = Lists::default();
        let user = UserId::generate();
        let first = lists.made(user, "Uno", &[]).await;
        for _ in 1..10 {
            lists.made(user, "Otra", &[]).await;
        }
        let input = input(&lists, user);
        let refused = lists.create().execute(input.clone()).await;
        assert_code(refused, "WATCHLIST_LIMIT_REACHED");
        let now = lists.clock.now();
        lists.store.delete(user, first.id, now).await.unwrap();
        let made = lists.create().execute(input).await.unwrap();
        assert!(matches!(made, Made::First(_)));
    }

    #[tokio::test]
    async fn whoever_deleted_too_many_records_makes_no_list() {
        let lists = Lists::default();
        let user = UserId::generate();
        let now = lists.clock.now();
        lists.store.claims.delete_more(user, DELETED_LIMIT, now);
        let refused = lists.create().execute(input(&lists, user)).await;
        assert_code(refused, "WATCHLIST_LIMIT_REACHED");
    }

    #[tokio::test]
    async fn an_instrument_that_does_not_exist_is_not_found() {
        let lists = Lists::default();
        let mut input = input(&lists, UserId::generate());
        input.details = details("Una", &[lists.instruments[0], InstrumentId::generate()]);
        let refused = lists.create().execute(input).await;
        assert_code(refused, "INSTRUMENT_NOT_FOUND");
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let lists = Lists::default();
        lists.store.outage.set(true);
        let refused = lists
            .create()
            .execute(input(&lists, UserId::generate()))
            .await;
        assert_code(refused, MarketsError::UNAVAILABLE);
    }
}
