//! `Market`, `Markets`, `PopularMarkets`, `Favorites` and `MarketPage`: the instruments with their prices as the
//! routes of Mercados answer them (BAR-32 spec §3.7, §3.8).

use barras_kernel::{Currency, Page};
use barras_markets::application::GetMarketOutput;
use barras_markets::domain::market_headline;
use barras_markets::domain::market_listing::{self, MarketListing};
use barras_markets::domain::market_quote;
use serde::Serialize;
use utoipa::ToSchema;

use super::Instrument;
use super::trend::InstrumentTrend;
use crate::timestamp::Timestamp;

/// An instrument's quote: its last price and its figures over the last 24 hours. Every number is a
/// decimal string.
// The realtime adapter's `MarketQuote`, field for field and word for word: the app refuses to build
// when the two schemas differ (ADR-0033).
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MarketQuote {
    /// The last price, in `currency`.
    #[schema(example = "88250.5")]
    price: String,
    /// The currency of the prices and of `quoteVolume24h`, by its ISO 4217 code.
    #[schema(example = "USD")]
    currency: String,
    /// The change of the price over 24 hours, in percent, with 2 decimals.
    #[schema(example = "-1.25")]
    change24h: String,
    /// The highest price of the last 24 hours.
    #[schema(example = "89900")]
    high24h: String,
    /// The lowest price of the last 24 hours.
    #[schema(example = "87010.25")]
    low24h: String,
    /// What was traded in the last 24 hours, in the instrument, such as bitcoins.
    #[schema(example = "1204.55")]
    volume24h: String,
    /// What was traded in the last 24 hours, in `currency`.
    #[schema(example = "106301244.12")]
    quote_volume24h: String,
    /// When the source gave the quote. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    at: Timestamp,
}

/// An instrument in a list of Mercados.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Market {
    pub(super) instrument: Instrument,
    /// When the instrument left the catalog's lists; `null` while it is listed.
    #[schema(value_type = Option<String>, format = DateTime)]
    delisted_at: Option<Timestamp>,
    /// Its latest quote, however old: `at` says when it was given. `null` when it has none.
    pub(super) quote: Option<MarketQuote>,
    /// The closes of its last 24 hourly bars, the oldest first, in the instrument's currency, each
    /// a decimal string: fewer when fewer exist, and the last of the hour under way.
    #[schema(max_items = 24)]
    pub(super) sparkline: Vec<String>,
}

/// A page of Mercados, by name.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Markets {
    items: Vec<Market>,
    /// What `after` takes to read the next page; `null` on the last.
    next: Option<String>,
}

/// The most traded cryptos, the most first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PopularMarkets {
    #[schema(max_items = 10)]
    items: Vec<Market>,
}

/// The instruments the person starred, the newest star first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Favorites {
    #[schema(max_items = 50)]
    items: Vec<Market>,
}

/// An instrument's page.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MarketPage {
    instrument: Instrument,
    /// When the instrument left the catalog's lists; `null` while it is listed.
    #[schema(value_type = Option<String>, format = DateTime)]
    delisted_at: Option<Timestamp>,
    /// Its latest quote, however old: `at` says when it was given. `null` when it has none.
    quote: Option<MarketQuote>,
    /// Its place in the trends; `null` when it was not ranked in the last 24 hours, as one without a
    /// quote of them, was delisted, or is ranked past the 8 first and the plan lacks
    /// `ALL_SUGGESTIONS`.
    trend: Option<InstrumentTrend>,
    /// Whether the person starred it.
    favorite: bool,
    /// Its newest headlines, the newest first, 3 at most; often none.
    #[schema(max_items = 3)]
    headlines: Vec<MarketHeadline>,
    /// Whom its prices and its headlines are owed to, which the screen that shows them must say;
    /// empty when no source prices it and it has no headline.
    sources: Vec<MarketAttribution>,
}

/// The headline of an article that names the instrument, which its link opens.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MarketHeadline {
    title: String,
    #[schema(format = "uri")]
    link: String,
    /// When the source published it. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    published_at: Timestamp,
    /// The section it was published in, as the source writes it in the link; `null` when it names
    /// none.
    #[schema(example = "economia")]
    section: Option<String>,
    /// The source, by its name in `sources`.
    #[schema(example = "El Espectador")]
    source: String,
}

/// Whom the prices or the headlines are owed to.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MarketAttribution {
    /// The source, named as it asks to be.
    source: String,
    /// The sentence to show beside the prices or the headlines.
    text: String,
    /// The page the sentence links to.
    #[schema(format = "uri")]
    link: String,
}

impl MarketQuote {
    fn of(quote: &market_quote::MarketQuote, currency: Currency) -> Self {
        Self {
            price: quote.price.decimal().to_string(),
            currency: currency.as_str().to_owned(),
            change24h: quote.change_24h.decimal().to_string(),
            high24h: quote.high_24h.decimal().to_string(),
            low24h: quote.low_24h.decimal().to_string(),
            volume24h: quote.volume_24h.decimal().to_string(),
            quote_volume24h: quote.quote_volume_24h.decimal().to_string(),
            at: quote.at.into(),
        }
    }
}

impl From<MarketListing> for Market {
    fn from(MarketListing { market, sparkline }: MarketListing) -> Self {
        let currency = market.instrument.currency;
        Self {
            instrument: market.instrument.into(),
            delisted_at: market.delisted_at.map(Timestamp::from),
            quote: market.quote.map(|quote| MarketQuote::of(&quote, currency)),
            sparkline: sparkline
                .into_iter()
                .map(|close| close.decimal().to_string())
                .collect(),
        }
    }
}

impl From<Page<MarketListing>> for Markets {
    fn from(page: Page<MarketListing>) -> Self {
        let page = page.map(Market::from);
        Self {
            items: page.items,
            next: page.next.map(|next| next.as_str().to_owned()),
        }
    }
}

impl From<Vec<MarketListing>> for PopularMarkets {
    fn from(listings: Vec<MarketListing>) -> Self {
        Self {
            items: listings.into_iter().map(Market::from).collect(),
        }
    }
}

impl From<Vec<MarketListing>> for Favorites {
    fn from(listings: Vec<MarketListing>) -> Self {
        Self {
            items: listings.into_iter().map(Market::from).collect(),
        }
    }
}

impl From<GetMarketOutput> for MarketPage {
    fn from(page: GetMarketOutput) -> Self {
        let currency = page.market.instrument.currency;
        Self {
            instrument: page.market.instrument.into(),
            delisted_at: page.market.delisted_at.map(Timestamp::from),
            quote: page
                .market
                .quote
                .map(|quote| MarketQuote::of(&quote, currency)),
            trend: page.trend.map(Into::into),
            favorite: page.favorite,
            headlines: page.headlines.into_iter().map(Into::into).collect(),
            sources: page.attributions.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<market_headline::MarketHeadline> for MarketHeadline {
    fn from(headline: market_headline::MarketHeadline) -> Self {
        Self {
            title: headline.title,
            link: headline.link,
            published_at: headline.published_at.into(),
            section: headline.section,
            source: headline.attribution.source.to_owned(),
        }
    }
}

impl From<market_listing::Attribution> for MarketAttribution {
    fn from(attribution: market_listing::Attribution) -> Self {
        Self {
            source: attribution.source.to_owned(),
            text: attribution.text.to_owned(),
            link: attribution.link.to_owned(),
        }
    }
}
