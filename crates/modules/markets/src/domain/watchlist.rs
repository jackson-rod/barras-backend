//! `Watchlist`: a list of instruments that a person on Pro names and orders (BAR-53 spec §3.10;
//! BAR-57 plan R2).

use std::collections::HashSet;
use std::fmt;

use barras_kernel::claim::{ClaimId, DELETED_LIMIT};
use barras_kernel::{InstrumentId, WrittenNameError, define_id, written_name};
use thiserror::Error;

use super::claim::{Content, RecordKind};
use super::errors::MarketsError;
use super::market_listing::MarketListing;

/// The most lists a person has. So they have no cursor: one answer holds them all.
pub const WATCHLIST_LIMIT: usize = 10;

/// The most instruments a list holds.
pub const WATCHLIST_INSTRUMENT_LIMIT: usize = 50;

/// The most characters a name keeps, counted as Unicode scalar values.
const MAX_NAME_LENGTH: usize = 40;

define_id!(
    /// Identifies a list.
    WatchlistId
);

impl From<WatchlistId> for ClaimId {
    fn from(id: WatchlistId) -> Self {
        Self::from_uuid(id.as_uuid())
    }
}

/// The name of a list, by the rule of every name a person writes. `Debug` hides it: it is theirs
/// alone.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct WatchlistName(String);

impl WatchlistName {
    /// Reads a name as a person typed it, and keeps it trimmed.
    pub fn parse(text: &str) -> Result<Self, WrittenNameError> {
        Ok(Self(written_name(text, MAX_NAME_LENGTH)?.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for WatchlistName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WatchlistName(******)")
    }
}

/// Why the instruments of a list are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum WatchedInstrumentsError {
    #[error("a list holds at most 50 instruments")]
    TooMany,
    #[error("a list holds an instrument once")]
    Repeated,
}

/// The instruments of a list, each once, in the order the person chose; none is a list too.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WatchedInstruments(Vec<InstrumentId>);

impl WatchedInstruments {
    pub fn new(ids: Vec<InstrumentId>) -> Result<Self, WatchedInstrumentsError> {
        if ids.len() > WATCHLIST_INSTRUMENT_LIMIT {
            return Err(WatchedInstrumentsError::TooMany);
        }
        let mut seen = HashSet::new();
        if !ids.iter().all(|id| seen.insert(*id)) {
            return Err(WatchedInstrumentsError::Repeated);
        }
        Ok(Self(ids))
    }

    pub fn ids(&self) -> &[InstrumentId] {
        &self.0
    }
}

/// What a person says of a list, whole, when they make it and when they change it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchlistDetails {
    pub name: WatchlistName,
    pub instruments: WatchedInstruments,
}

impl WatchlistDetails {
    /// The list as sent, by which a repeat is told. A test pins its text: written another way, it
    /// would refuse the honest repeat of a list that was made before.
    pub fn content(&self) -> Content {
        let named = Content::of(RecordKind::Watchlist).field("name", self.name.as_str());
        let ids = self.instruments.ids().iter();
        ids.fold(named, |sent, id| sent.field("instrument", id))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watchlist {
    pub id: WatchlistId,
    pub details: WatchlistDetails,
}

/// The lists of a person, the oldest first, and each instrument that any of them holds, once,
/// listed or delisted, by name and then by id.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WatchedMarkets {
    pub lists: Vec<Watchlist>,
    pub instruments: Vec<MarketListing>,
}

/// Whether a person who has `kept` lists, and deleted `deleted` records whose ids are still
/// guarded, makes another.
pub fn may_add(kept: usize, deleted: usize) -> Result<(), MarketsError> {
    if kept >= WATCHLIST_LIMIT || deleted >= DELETED_LIMIT {
        return Err(MarketsError::WatchlistLimitReached);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "01a28818-3aaf-72c3-88d2-bee735a927e1";
    const TWO: &str = "01a28818-3aaf-72c3-88d2-bee735a927e2";

    #[test]
    fn a_name_has_1_to_40_characters_once_trimmed_and_debug_hides_it() {
        let longest = "ñ".repeat(40);
        let name = WatchlistName::parse(&format!("  {longest} ")).unwrap();
        assert_eq!(name.as_str(), longest);
        assert_eq!(format!("{name:?}"), "WatchlistName(******)");
        for (text, refusal) in [
            ("ñ".repeat(41), WrittenNameError::TooLong),
            (" \t ".to_owned(), WrittenNameError::Empty),
            (
                "Mis\ncriptos".to_owned(),
                WrittenNameError::ForbiddenCharacter,
            ),
        ] {
            assert_eq!(WatchlistName::parse(&text), Err(refusal));
        }
    }

    #[test]
    fn a_list_holds_from_none_to_50_instruments_each_once_in_their_order() {
        let mut ids: Vec<_> = (0..51).map(|_| InstrumentId::generate()).collect();
        assert_eq!(WatchedInstruments::new(vec![]).unwrap().ids(), []);
        let too_many = WatchedInstruments::new(ids.clone());
        assert_eq!(too_many, Err(WatchedInstrumentsError::TooMany));
        ids.truncate(50);
        ids.reverse();
        assert_eq!(WatchedInstruments::new(ids.clone()).unwrap().ids(), ids);
        ids[49] = ids[0];
        let repeated = WatchedInstruments::new(ids);
        assert_eq!(repeated, Err(WatchedInstrumentsError::Repeated));
    }

    #[test]
    fn a_list_is_written_with_its_name_and_its_instruments_in_order() {
        let ids = [TWO, ONE].map(|id| InstrumentId::parse(id).unwrap());
        let details = WatchlistDetails {
            name: WatchlistName::parse("Las mías").unwrap(),
            instruments: WatchedInstruments::new(ids.to_vec()).unwrap(),
        };
        assert_eq!(
            details.content().as_str(),
            format!(
                "record:9=watchlist\nname:9=Las mías\ninstrument:36={TWO}\ninstrument:36={ONE}\n"
            )
        );
    }

    #[test]
    fn a_person_makes_10_lists_unless_they_deleted_too_many_records() {
        assert!(may_add(9, DELETED_LIMIT - 1).is_ok());
        for (kept, deleted) in [(10, 0), (0, DELETED_LIMIT)] {
            let refused = may_add(kept, deleted);
            assert!(matches!(refused, Err(MarketsError::WatchlistLimitReached)));
        }
    }
}
