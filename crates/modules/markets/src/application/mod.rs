//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod bars_report;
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
mod prune_bars;
mod publish_quote;
mod read_ticker;
mod record_minute_bars;
mod save_quotes;
mod score_trends;
mod star_instrument;
mod unstar_instrument;

pub use bars_report::{BarsReport, FailedPair};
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

    use barras_kernel::AppError;

    use crate::domain::errors::MarketsError;

    /// Asserts that a use case failed with the error of `code`.
    pub(crate) fn assert_code<T: Debug>(result: Result<T, MarketsError>, code: &str) {
        assert_eq!(result.unwrap_err().code(), code);
    }
}
