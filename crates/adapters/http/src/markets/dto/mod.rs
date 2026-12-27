//! The query of the lists and the answers of the routes (BAR-33 plan R5, R6, S9). The
//! query reads each parameter as it travels and checks it by hand through `Refusals`, so that one
//! `VALIDATION_FAILED` names every parameter at once.

mod instrument;
mod instrument_page;
mod market;
mod market_bars;
mod trend;
mod trend_history;

pub(super) use instrument::{Instrument, Instruments};
pub(super) use instrument_page::InstrumentPage;
pub(super) use market::{Favorites, MarketPage, Markets, PopularMarkets};
pub(super) use market_bars::{BarsQuery, MarketBars};
pub(super) use trend::Trends;
pub(super) use trend_history::{TrendHistory, TrendHistoryQuery};
