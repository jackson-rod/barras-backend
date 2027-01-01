//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod bars_report;
mod create_watchlist;
mod delete_watchlist;
mod edit_watchlist;
mod get_bars;
mod get_day_closes;
mod get_instrument;
mod get_market;
mod get_prices;
mod get_trend_history;
mod keep_bars;
mod list_aliases;
mod list_favorites;
mod list_instruments;
mod list_markets;
mod list_popular;
mod list_sourced_instruments;
mod list_trends;
mod list_watchlists;
mod prune_bars;
mod publish_quote;
mod read_ticker;
mod record_minute_bars;
mod save_quotes;
mod score_trends;
mod star_instrument;
mod unstar_instrument;

pub use bars_report::{BarsReport, FailedPair};
pub use create_watchlist::{CreateWatchlist, CreateWatchlistInput};
pub use delete_watchlist::DeleteWatchlist;
pub use edit_watchlist::{EditWatchlist, EditWatchlistInput};
pub use get_bars::{GetBars, GetBarsInput};
pub use get_day_closes::GetDayCloses;
pub use get_instrument::GetInstrument;
pub use get_market::{GetMarket, GetMarketOutput};
pub use get_prices::{GetPrices, GetPricesInput};
pub use get_trend_history::GetTrendHistory;
pub use keep_bars::KeepBars;
pub use list_aliases::ListAliases;
pub use list_favorites::ListFavorites;
pub use list_instruments::{ListInstruments, ListInstrumentsInput};
pub use list_markets::ListMarkets;
pub use list_popular::ListPopular;
pub use list_sourced_instruments::ListSourcedInstruments;
pub use list_trends::{ListTrends, ListTrendsOutput};
pub use list_watchlists::{ListWatchlists, ListWatchlistsOutput};
pub use prune_bars::{PruneBars, PruneBarsOutput};
pub use publish_quote::PublishQuote;
pub use read_ticker::{ReadTicker, ReadTickerOutput};
pub use record_minute_bars::RecordMinuteBars;
pub use save_quotes::SaveQuotes;
pub use score_trends::{ScoreTrends, ScoreTrendsOutput, TopChange};
pub use star_instrument::StarInstrument;
pub use unstar_instrument::UnstarInstrument;

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Debug;
    use std::sync::Arc;

    use barras_kernel::{AppError, Clock, FixedClock, InstrumentId, UserId, uuid_at};
    use time::macros::datetime;

    use super::{CreateWatchlist, CreateWatchlistInput};
    use crate::domain::errors::MarketsError;
    use crate::domain::instrument_class::InstrumentClass::{Crypto, Stocks};
    use crate::domain::watchlist::{
        WatchedInstruments, Watchlist, WatchlistDetails, WatchlistId, WatchlistName,
    };
    use crate::testing::{FakeInstruments, FakeMarkets, FakeWatchlists, sample};

    /// Asserts that a use case failed with the error of `code`.
    pub(crate) fn assert_code<T: Debug>(result: Result<T, MarketsError>, code: &str) {
        assert_eq!(result.unwrap_err().code(), code);
    }

    /// The fake of the lists, over a catalog of a crypto, a share and a delisted crypto.
    pub(crate) struct Lists {
        pub(crate) instruments: [InstrumentId; 3],
        pub(crate) store: Arc<FakeWatchlists>,
        pub(crate) clock: Arc<FixedClock>,
    }

    impl Default for Lists {
        fn default() -> Self {
            let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
            let ecopetrol = sample("ECOPETROL", "Ecopetrol", Stocks);
            let gone = sample("DOGE-USD", "Dogecoin", Crypto);
            let instruments = [bitcoin.id, ecopetrol.id, gone.id];
            let catalog = FakeInstruments::with([bitcoin, ecopetrol]).and_delisted([gone]);
            let markets = Arc::new(FakeMarkets::of(catalog));
            Self {
                instruments,
                store: Arc::new(FakeWatchlists::over(markets)),
                clock: Arc::new(FixedClock::new(datetime!(2027-01-01 12:00 UTC))),
            }
        }
    }

    impl Lists {
        pub(crate) fn create(&self) -> CreateWatchlist {
            CreateWatchlist {
                watchlists: self.store.clone(),
                clock: self.clock.clone(),
            }
        }

        /// A list the person made.
        pub(crate) async fn made(
            &self,
            user: UserId,
            name: &str,
            instruments: &[InstrumentId],
        ) -> Watchlist {
            let input = CreateWatchlistInput {
                user,
                id: WatchlistId::from_uuid(uuid_at(self.clock.now())),
                details: details(name, instruments),
            };
            self.create().execute(input).await.unwrap().into_record()
        }
    }

    pub(crate) fn details(name: &str, instruments: &[InstrumentId]) -> WatchlistDetails {
        WatchlistDetails {
            name: WatchlistName::parse(name).unwrap(),
            instruments: WatchedInstruments::new(instruments.to_vec()).unwrap(),
        }
    }
}
