//! The fakes of the module's ports, in memory, for its own tests and for the tests of the crates
//! that wire it. Each keeps to its port's contract as its adapter does.
#![allow(clippy::expect_used)] // test support: a sample's symbol or alias is a value of the test, which must be one

mod favorites;
mod headlines;
mod market_data;
mod markets;
mod price_alerts;
mod reached_alerts;
mod trends;
mod watchlists;

use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use barras_kernel::{Currency, InstrumentId, Page, PageLimit};
use thiserror::Error;
use time::OffsetDateTime;

use crate::domain::alias::{Alias, InstrumentAlias};
use crate::domain::errors::MarketsError;
use crate::domain::instrument::{self, Instrument, InstrumentFilter, SourcedInstrument};
use crate::domain::instrument_class::InstrumentClass;
use crate::domain::search_text::SearchText;
use crate::domain::symbol::Symbol;
use crate::ports::InstrumentStore;

pub use favorites::FakeFavorites;
pub use headlines::{FakeLatestHeadlines, sample_headline};
pub use market_data::{
    FakeBars, FakePair, FakeQuotePublisher, FakeQuotes, FakeSource, sample_bar, sample_quote,
};

pub use markets::FakeMarkets;
pub use price_alerts::FakePriceAlerts;
pub use reached_alerts::{FakeAlertNotices, FakeReachedAlerts, FakeTrackerPlans, reached_alert};
pub use trends::{FakeHeadlineCounts, FakeTrendPublisher};
pub use watchlists::FakeWatchlists;

/// What the fake's outage gives as the source of its error.
#[derive(Debug, Error)]
#[error("the fake is down")]
struct Down;

/// A switch that makes the fake fail as Postgres would while it is down: with `Unavailable`.
#[derive(Debug, Default)]
pub struct Outage(AtomicBool);

impl Outage {
    pub fn set(&self, down: bool) {
        self.0.store(down, Ordering::SeqCst);
    }

    fn check(&self) -> Result<(), MarketsError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(MarketsError::Unavailable(Box::new(Down)));
        }
        Ok(())
    }
}

/// An instrument of the catalog, and when it was delisted; none while it is listed.
#[derive(Debug)]
struct Entry {
    instrument: Instrument,
    delisted_at: Option<OffsetDateTime>,
}

/// The catalog in memory. It orders the names by Rust's order of bytes, while Postgres orders them
/// under its collation, glibc's: the two agree on names that are each one word of ASCII letters, a
/// capital and then lower case, so a test that pages by name gives such names.
#[derive(Debug, Default)]
pub struct FakeInstruments {
    entries: Vec<Entry>,
    aliases: Vec<InstrumentAlias>,
    pub outage: Outage,
}

impl FakeInstruments {
    /// A catalog that lists these instruments.
    pub fn with(listed: impl IntoIterator<Item = Instrument>) -> Self {
        Self::default().holding(listed, None)
    }

    /// The catalog with these instruments too, delisted: never deleted, so a page may still start
    /// after one.
    pub fn and_delisted(self, delisted: impl IntoIterator<Item = Instrument>) -> Self {
        self.holding(delisted, Some(FAKE_DELISTED_AT))
    }

    /// The catalog with these aliases too, each of an instrument it holds.
    pub fn and_aliases(mut self, aliases: impl IntoIterator<Item = InstrumentAlias>) -> Self {
        self.aliases.extend(aliases);
        self
    }

    fn holding(
        mut self,
        instruments: impl IntoIterator<Item = Instrument>,
        delisted_at: Option<OffsetDateTime>,
    ) -> Self {
        let entry = |instrument| Entry {
            instrument,
            delisted_at,
        };
        self.entries.extend(instruments.into_iter().map(entry));
        self
    }

    fn listed_ones(&self) -> impl Iterator<Item = &Instrument> {
        self.entries
            .iter()
            .filter(|entry| entry.delisted_at.is_none())
            .map(|entry| &entry.instrument)
    }

    /// Whether an instrument listed now has the id.
    fn lists(&self, id: InstrumentId) -> bool {
        self.listed_ones().any(|instrument| instrument.id == id)
    }

    /// The place of the instrument with the id, listed or delisted; none when no instrument has it.
    fn place_of(&self, id: InstrumentId) -> Option<(&str, InstrumentId)> {
        Some(place(&self.entry(id)?.instrument))
    }

    fn entry(&self, id: InstrumentId) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.instrument.id == id)
    }
}

/// An instrument's place in the list: by name, then by id.
fn place(instrument: &Instrument) -> (&str, InstrumentId) {
    (&instrument.name, instrument.id)
}

/// Whether the filter keeps the instrument: of its class, and with the text in its name or its
/// symbol in any case, as `strpos(lower(…), lower(…))` finds it.
fn keeps(filter: &InstrumentFilter, instrument: &Instrument) -> bool {
    let holds = |text: &SearchText| {
        let text = text.as_str().to_lowercase();
        [instrument.name.as_str(), instrument.symbol.as_str()]
            .into_iter()
            .any(|field| field.to_lowercase().contains(&text))
    };
    filter.class.is_none_or(|class| class == instrument.class)
        && filter.text.as_ref().is_none_or(holds)
}

#[async_trait]
impl InstrumentStore for FakeInstruments {
    async fn page(
        &self,
        filter: &InstrumentFilter,
        after: Option<InstrumentId>,
        limit: PageLimit,
    ) -> Result<Page<Instrument>, MarketsError> {
        self.outage.check()?;
        // `after` is found among every instrument, a delisted one too, and before the filter.
        let start = match after.map(|id| self.place_of(id)) {
            Some(None) => {
                return Ok(Page {
                    items: Vec::new(),
                    next: None,
                });
            }
            start => start.flatten(),
        };
        let mut read: Vec<Instrument> = self
            .listed_ones()
            .filter(|instrument| keeps(filter, instrument))
            .filter(|instrument| start.is_none_or(|start| place(instrument) > start))
            .cloned()
            .collect();
        read.sort_by(|one, other| place(one).cmp(&place(other)));
        read.truncate(limit.get() as usize + 1);
        instrument::page_of(read, limit, |instrument| instrument.id)
    }

    async fn listed(&self, id: InstrumentId) -> Result<Option<Instrument>, MarketsError> {
        self.outage.check()?;
        let found = self.listed_ones().find(|instrument| instrument.id == id);
        Ok(found.cloned())
    }

    async fn sourced(&self, source: &str) -> Result<Vec<SourcedInstrument>, MarketsError> {
        self.outage.check()?;
        let mut sourced: Vec<_> = self
            .listed_ones()
            .filter(|instrument| {
                source == FAKE_SOURCE && instrument.class == InstrumentClass::Crypto
            })
            .map(sourced)
            .collect();
        sourced.sort_by(|one, other| one.symbol.as_str().cmp(other.symbol.as_str()));
        Ok(sourced)
    }

    async fn aliases(&self) -> Result<Vec<InstrumentAlias>, MarketsError> {
        self.outage.check()?;
        let of_a_listed_one = |one: &&InstrumentAlias| self.lists(one.instrument);
        let mut aliases: Vec<_> = self
            .aliases
            .iter()
            .filter(of_a_listed_one)
            .cloned()
            .collect();
        aliases.sort_by(|one, other| {
            let by_instrument = one.instrument.cmp(&other.instrument);
            by_instrument.then_with(|| one.alias.as_str().cmp(other.alias.as_str()))
        });
        Ok(aliases)
    }
}

/// When every delisted instrument of a fake catalog was delisted.
pub const FAKE_DELISTED_AT: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

/// The source that prices every crypto of a fake catalog, and no stock.
pub const FAKE_SOURCE: &str = "bitstamp";

/// The instrument as its source prices it, its pair written as Bitstamp writes it: `btcusd` for
/// `BTC-USD`.
pub fn sourced(instrument: &Instrument) -> SourcedInstrument {
    SourcedInstrument {
        id: instrument.id,
        symbol: instrument.symbol.clone(),
        currency: instrument.currency,
        pair: instrument
            .symbol
            .as_str()
            .replace('-', "")
            .to_ascii_lowercase(),
    }
}

/// A name of the instrument.
pub fn alias(instrument: &Instrument, text: &str) -> InstrumentAlias {
    InstrumentAlias {
        instrument: instrument.id,
        alias: Alias::new(text).expect("a sample's alias is an alias"),
    }
}

/// An instrument of the class under a new id: in dollars if a crypto, in pesos if a stock.
/// Onboarding names none.
pub fn sample(symbol: &str, name: &str, class: InstrumentClass) -> Instrument {
    let currency = match class {
        InstrumentClass::Crypto => Currency::USD,
        InstrumentClass::Stocks => Currency::COP,
    };
    Instrument {
        id: InstrumentId::generate(),
        symbol: Symbol::new(symbol).expect("a sample's symbol is a symbol"),
        name: name.to_owned(),
        class,
        currency,
        onboarding_code: None,
    }
}
