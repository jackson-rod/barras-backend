//! `MarketListing`: an instrument as Mercados shows it, with its quote and its sparkline (BAR-32
//! spec §3.8; BAR-36 plan, Shapes).

use std::collections::HashSet;

use barras_kernel::InstrumentId;
use time::OffsetDateTime;

use super::instrument::Instrument;
use super::market_number::MarketPrice;
use super::market_quote::MarketQuote;

/// How many closes a sparkline has at most: those of the last 24 hourly bars.
pub const SPARKLINE_CLOSES: u32 = 24;

/// An instrument, listed or delisted, and its latest quote, in force or not. Its fields are
/// public: each holds its own rule, and only a store makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotedInstrument {
    pub instrument: Instrument,
    /// None while it is listed.
    pub delisted_at: Option<OffsetDateTime>,
    /// The code of the source that prices it, such as `bitstamp`; none when none does.
    pub source: Option<String>,
    pub quote: Option<MarketQuote>,
}

/// An item of the lists of Mercados.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketListing {
    pub market: QuotedInstrument,
    /// The closes of its last hourly bars, the oldest first: `SPARKLINE_CLOSES` at most, fewer
    /// when fewer exist.
    pub sparkline: Vec<MarketPrice>,
}

impl MarketListing {
    pub fn id(&self) -> InstrumentId {
        self.market.instrument.id
    }
}

/// Whom the figures of a source are owed to, which the screen that shows them must say
/// (ADR-0012).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribution {
    /// The source, named as it asks to be.
    pub source: &'static str,
    pub text: &'static str,
    pub link: &'static str,
}

/// Whom the prices of each source are owed to, by the source's code in the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceAttributions(pub Vec<(&'static str, Attribution)>);

impl SourceAttributions {
    /// Whom the prices of a source are owed to: nobody, when no source prices the instrument.
    pub fn of(&self, source: Option<&str>) -> Vec<Attribution> {
        self.of_each([source])
    }

    /// Whom the prices of several sources are owed to, each once, whatever their order.
    pub fn of_each<'a>(
        &self,
        sources: impl IntoIterator<Item = Option<&'a str>>,
    ) -> Vec<Attribution> {
        let sources: HashSet<&str> = sources.into_iter().flatten().collect();
        let of_them = self.0.iter().filter(|(code, _)| sources.contains(code));
        of_them.map(|(_, attribution)| *attribution).collect()
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::PageLimit;

    use super::*;
    use crate::domain::instrument::page_of;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::testing::sample;

    #[test]
    fn a_page_of_listings_points_after_the_instrument_of_the_last_kept() {
        let listing = |symbol, name| MarketListing {
            market: QuotedInstrument {
                instrument: sample(symbol, name, Crypto),
                delisted_at: None,
                source: None,
                quote: None,
            },
            sparkline: vec![],
        };
        let read = vec![listing("BTC-USD", "Bitcoin"), listing("ETH-USD", "Ether")];
        let limit = PageLimit::new(1).unwrap();

        let page = page_of(read.clone(), limit, MarketListing::id).unwrap();

        assert_eq!(page.items, read[..1]);
        let next = page.next.map(|cursor| cursor.as_str().to_owned());
        assert_eq!(next, Some(read[0].market.instrument.id.to_string()));
    }
}
