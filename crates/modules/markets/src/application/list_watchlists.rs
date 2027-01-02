//! `ListWatchlists`: the lists of a person (BAR-53 spec §3.10; BAR-57 plan R2).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::MarketsError;
use crate::domain::market_listing::{Attribution, SourceAttributions};
use crate::domain::watchlist::WatchedMarkets;
use crate::ports::WatchlistStore;

/// Every list of the person's, the oldest first, and beside them each instrument they hold, once.
pub struct ListWatchlists {
    pub watchlists: Arc<dyn WatchlistStore>,
    pub attributions: SourceAttributions,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListWatchlistsOutput {
    pub watched: WatchedMarkets,
    /// Whom the prices shown are owed to.
    pub attributions: Vec<Attribution>,
}

impl ListWatchlists {
    pub async fn execute(&self, user: UserId) -> Result<ListWatchlistsOutput, MarketsError> {
        let watched = self.watchlists.list(user).await?;
        let shown = watched.instruments.iter();
        let sources = shown.map(|listing| listing.market.source.as_deref());
        Ok(ListWatchlistsOutput {
            attributions: self.attributions.of_each(sources),
            watched,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::{Lists, assert_code};
    use crate::testing::{FAKE_DELISTED_AT, FAKE_SOURCE};

    const OWED: Attribution = Attribution {
        source: "Bitstamp",
        text: "Market data by Bitstamp",
        link: "https://www.bitstamp.net",
    };

    fn list(lists: &Lists) -> ListWatchlists {
        ListWatchlists {
            watchlists: lists.store.clone(),
            attributions: SourceAttributions(vec![(FAKE_SOURCE, OWED)]),
        }
    }

    #[tokio::test]
    async fn the_lists_come_as_they_were_made_with_each_instrument_once_and_its_credits() {
        let lists = Lists::default();
        let [bitcoin, ecopetrol, gone] = lists.instruments;
        let user = UserId::generate();
        let first = lists.made(user, "Uno", &[gone, bitcoin]).await;
        let second = lists.made(user, "Dos", &[bitcoin, ecopetrol]).await;
        lists.made(UserId::generate(), "De otra persona", &[]).await;

        let listed = list(&lists).execute(user).await.unwrap();

        assert_eq!(listed.watched.lists, [first, second]);
        let held = listed.watched.instruments;
        let ids: Vec<_> = held.iter().map(|listing| listing.id()).collect();
        assert_eq!(ids, [bitcoin, gone, ecopetrol]);
        assert_eq!(held[1].market.delisted_at, Some(FAKE_DELISTED_AT));
        assert_eq!(listed.attributions, [OWED]);
    }

    #[tokio::test]
    async fn without_a_price_shown_nobody_is_credited() {
        let lists = Lists::default();
        let user = UserId::generate();
        lists.made(user, "Acciones", &[lists.instruments[1]]).await;
        let listed = list(&lists).execute(user).await.unwrap();
        assert_eq!(listed.attributions, []);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let lists = Lists::default();
        lists.store.outage.set(true);
        let result = list(&lists).execute(UserId::generate()).await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }
}
