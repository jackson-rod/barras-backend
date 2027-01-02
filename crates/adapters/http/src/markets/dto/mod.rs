//! The query of the lists and the answers of the routes (BAR-33 plan R5, R6, S9). The
//! query reads each parameter as it travels and checks it by hand through `Refusals`, so that one
//! `VALIDATION_FAILED` names every parameter at once, as the bodies of the lists and the price alerts do
//! their fields.

mod instrument;
mod instrument_page;
mod market;
mod market_bars;
mod price_alert;
mod trend;
mod trend_history;
mod watchlist;

pub(super) use instrument::{Instrument, Instruments};
pub(super) use instrument_page::InstrumentPage;
pub(super) use market::{Favorites, MarketPage, Markets, PopularMarkets};
pub(super) use market_bars::{BarsQuery, MarketBars};
pub(super) use price_alert::{NewPriceAlert, PriceAlert, PriceAlertUpdate, PriceAlerts};
pub(super) use trend::Trends;
pub(super) use trend_history::{TrendHistory, TrendHistoryQuery};
pub(super) use watchlist::{NewWatchlist, Watchlist, WatchlistUpdate, Watchlists};

use barras_kernel::InstrumentId;

use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// The id of an instrument, which may be of none.
fn instrument_id(refusals: &mut Refusals, key: &str, text: &str) -> Option<InstrumentId> {
    refusals.read(key, InstrumentId::parse(text), IS_NOT_VALID)
}
