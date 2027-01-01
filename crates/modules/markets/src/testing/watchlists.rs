//! The fake of each person's lists, over the fake of Mercados, whose listings it answers.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use barras_kernel::UserId;
use barras_kernel::claim::FakeClaims;
use time::OffsetDateTime;

use super::market_data::lock;
use super::{FakeMarkets, Outage, place};
use crate::domain::claim::{Attempt, Made};
use crate::domain::errors::MarketsError;
use crate::domain::watchlist::{
    WatchedInstruments, WatchedMarkets, Watchlist, WatchlistDetails, WatchlistId, may_add,
};
use crate::ports::WatchlistStore;

/// The lists in memory, in the order they were made.
#[derive(Debug, Default)]
pub struct FakeWatchlists {
    markets: Arc<FakeMarkets>,
    lists: Mutex<Vec<(UserId, Watchlist)>>,
    pub claims: Arc<FakeClaims>,
    pub outage: Outage,
}

impl FakeWatchlists {
    /// No list yet, over these markets.
    pub fn over(markets: Arc<FakeMarkets>) -> Self {
        Self {
            markets,
            ..Self::default()
        }
    }

    fn lists_of(&self, user: UserId) -> Vec<Watchlist> {
        let lists = lock(&self.lists);
        let own = lists.iter().filter(|(of, _)| *of == user);
        own.map(|(_, list)| list.clone()).collect()
    }

    fn all_exist(&self, instruments: &WatchedInstruments) -> Result<(), MarketsError> {
        let exists = |id| self.markets.instruments.entry(id).is_some();
        if instruments.ids().iter().copied().all(exists) {
            Ok(())
        } else {
            Err(MarketsError::InstrumentNotFound)
        }
    }
}

#[async_trait]
impl WatchlistStore for FakeWatchlists {
    async fn list(&self, user: UserId) -> Result<WatchedMarkets, MarketsError> {
        self.outage.check()?;
        let lists = self.lists_of(user);
        let held = lists.iter().flat_map(|list| list.details.instruments.ids());
        let held: HashSet<_> = held.copied().collect();
        let listing = |id| self.markets.listing_of(id);
        let mut instruments: Vec<_> = held.into_iter().filter_map(listing).collect();
        instruments.sort_by(|one, other| {
            place(&one.market.instrument).cmp(&place(&other.market.instrument))
        });
        Ok(WatchedMarkets { lists, instruments })
    }

    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<WatchlistId, WatchlistDetails>,
        at: OffsetDateTime,
    ) -> Result<Made<Watchlist>, MarketsError> {
        self.outage.check()?;
        let Attempt { id, sent, judged } = attempt;
        let own = self.lists_of(user);
        if self.claims.is_repeat(user, id.into(), &sent)? {
            let kept = own.into_iter().find(|list| list.id == id);
            return kept
                .map(Made::Repeat)
                .ok_or(MarketsError::WatchlistNotFound);
        }
        let details = judged?;
        may_add(own.len(), self.claims.deleted(user, at))?;
        self.all_exist(&details.instruments)?;
        let list = Watchlist { id, details };
        lock(&self.lists).push((user, list.clone()));
        self.claims.keep(user, id.into(), sent);
        Ok(Made::First(list))
    }

    async fn edit(
        &self,
        user: UserId,
        list: Watchlist,
        _: OffsetDateTime,
    ) -> Result<Watchlist, MarketsError> {
        self.outage.check()?;
        let mut lists = lock(&self.lists);
        let mut own = lists.iter_mut().filter(|(of, _)| *of == user);
        let kept = own.find(|(_, kept)| kept.id == list.id);
        let (_, kept) = kept.ok_or(MarketsError::WatchlistNotFound)?;
        self.all_exist(&list.details.instruments)?;
        kept.clone_from(&list);
        Ok(list)
    }

    async fn delete(
        &self,
        user: UserId,
        id: WatchlistId,
        at: OffsetDateTime,
    ) -> Result<(), MarketsError> {
        self.outage.check()?;
        let mut lists = lock(&self.lists);
        let kept = lists.len();
        lists.retain(|(of, list)| (*of, list.id) != (user, id));
        if lists.len() == kept {
            return Err(MarketsError::WatchlistNotFound);
        }
        self.claims.delete(user, id.into(), at);
        Ok(())
    }
}
