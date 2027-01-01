//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod alert_level;
mod bars_report;
mod check_price_alerts;
mod create_price_alert;
mod create_watchlist;
mod delete_price_alert;
mod delete_watchlist;
mod edit_price_alert;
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
mod list_price_alerts;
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
pub use check_price_alerts::{CheckPriceAlerts, CheckPriceAlertsOutput};
pub use create_price_alert::{CreatePriceAlert, CreatePriceAlertInput};
pub use create_watchlist::{CreateWatchlist, CreateWatchlistInput};
pub use delete_price_alert::DeletePriceAlert;
pub use delete_watchlist::DeleteWatchlist;
pub use edit_price_alert::{EditPriceAlert, EditPriceAlertInput};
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
pub use list_price_alerts::ListPriceAlerts;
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

    use super::{CreatePriceAlert, CreatePriceAlertInput, CreateWatchlist, CreateWatchlistInput};
    use crate::domain::errors::MarketsError;
    use crate::domain::instrument_class::InstrumentClass::{Crypto, Stocks};
    use crate::domain::market_number::MarketPrice;
    use crate::domain::price_alert::{PriceAlert, PriceAlertId, PriceAsked};
    use crate::domain::watchlist::{
        WatchedInstruments, Watchlist, WatchlistDetails, WatchlistId, WatchlistName,
    };
    use crate::ports::QuoteStore;
    use crate::testing::{
        FakeInstruments, FakeMarkets, FakePriceAlerts, FakeWatchlists, sample, sample_quote,
    };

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

    /// The fake of the price alerts, over a catalog of a crypto at 100 dollars, a share and a
    /// delisted crypto, each of the two quoted too.
    pub(crate) struct Alerts {
        pub(crate) instruments: [InstrumentId; 3],
        pub(crate) markets: Arc<FakeMarkets>,
        pub(crate) store: Arc<FakePriceAlerts>,
        pub(crate) clock: Arc<FixedClock>,
    }

    impl Alerts {
        pub(crate) async fn start() -> Self {
            let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
            let ecopetrol = sample("ECOPETROL", "Ecopetrol", Stocks);
            let gone = sample("DOGE-USD", "Dogecoin", Crypto);
            let instruments = [bitcoin.id, ecopetrol.id, gone.id];
            let catalog = FakeInstruments::with([bitcoin, ecopetrol]).and_delisted([gone]);
            let alerts = Self {
                instruments,
                markets: Arc::new(FakeMarkets::of(catalog)),
                store: Arc::default(),
                clock: Arc::new(FixedClock::new(datetime!(2027-01-01 12:00 UTC))),
            };
            for instrument in instruments {
                alerts.quote(instrument, 100).await;
            }
            alerts
        }

        /// The instrument is at `price` now.
        pub(crate) async fn quote(&self, instrument: InstrumentId, price: u32) {
            let quote = sample_quote(instrument, price, self.clock.now());
            self.markets.quotes.save(&[quote]).await.unwrap();
        }

        pub(crate) fn create(&self) -> CreatePriceAlert {
            CreatePriceAlert {
                alerts: self.store.clone(),
                markets: self.markets.clone(),
                clock: self.clock.clone(),
            }
        }

        /// What the person asks: to be told that the crypto reached `price`.
        pub(crate) fn input(&self, user: UserId, price: &str) -> CreatePriceAlertInput {
            CreatePriceAlertInput {
                user,
                id: PriceAlertId::from_uuid(uuid_at(self.clock.now())),
                asked: PriceAsked {
                    instrument: self.instruments[0],
                    price: MarketPrice::parse(price).unwrap(),
                },
            }
        }

        /// An alert the person made, of the crypto at `price`.
        pub(crate) async fn made(&self, user: UserId, price: &str) -> PriceAlert {
            let made = self.create().execute(self.input(user, price)).await;
            made.unwrap().into_record()
        }
    }
}
