//! The fake of each person's favourites, over the fake of Mercados, whose listings it answers.

use std::cmp::Reverse;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use barras_kernel::{InstrumentId, UserId};
use time::OffsetDateTime;

use super::market_data::lock;
use super::{FakeMarkets, Outage};
use crate::domain::errors::MarketsError;
use crate::domain::favorite::{self, Held, Star};
use crate::domain::market_listing::MarketListing;
use crate::ports::FavoriteStore;

/// The favourites in memory.
#[derive(Debug, Default)]
pub struct FakeFavorites {
    markets: Arc<FakeMarkets>,
    stars: Mutex<Vec<(UserId, InstrumentId, OffsetDateTime)>>,
    pub outage: Outage,
}

impl FakeFavorites {
    /// No star yet, over these markets.
    pub fn over(markets: Arc<FakeMarkets>) -> Self {
        Self {
            markets,
            ..Self::default()
        }
    }

    /// Keeps a star without asking anything, as one made before the test, such as that of an
    /// instrument delisted since.
    pub fn starred(&self, user: UserId, instrument: InstrumentId, at: OffsetDateTime) {
        lock(&self.stars).push((user, instrument, at));
    }

    /// The person's stars, in the order they were kept.
    pub fn stars_of(&self, user: UserId) -> Vec<(InstrumentId, OffsetDateTime)> {
        lock(&self.stars)
            .iter()
            .filter(|(of, ..)| *of == user)
            .map(|(_, instrument, at)| (*instrument, *at))
            .collect()
    }
}

#[async_trait]
impl FavoriteStore for FakeFavorites {
    async fn list(&self, user: UserId) -> Result<Vec<MarketListing>, MarketsError> {
        self.outage.check()?;
        let mut stars = self.stars_of(user);
        stars.sort_by_key(|(instrument, at)| (Reverse(*at), *instrument));
        let listing = |(instrument, _)| self.markets.listing_of(instrument);
        Ok(stars.into_iter().filter_map(listing).collect())
    }

    async fn is_starred(
        &self,
        user: UserId,
        instrument: InstrumentId,
    ) -> Result<bool, MarketsError> {
        self.outage.check()?;
        let stars = self.stars_of(user);
        Ok(stars.iter().any(|(starred, _)| *starred == instrument))
    }

    async fn star(
        &self,
        user: UserId,
        instrument: InstrumentId,
        at: OffsetDateTime,
    ) -> Result<(), MarketsError> {
        let held = Held {
            starred: self.is_starred(user, instrument).await?,
            listed: self.markets.instruments.lists(instrument),
            favorites: self.stars_of(user).len(),
        };
        if favorite::star(held)? == Star::New {
            self.starred(user, instrument, at);
        }
        Ok(())
    }

    async fn unstar(&self, user: UserId, instrument: InstrumentId) -> Result<(), MarketsError> {
        self.outage.check()?;
        lock(&self.stars).retain(|(of, starred, _)| (*of, *starred) != (user, instrument));
        Ok(())
    }
}
