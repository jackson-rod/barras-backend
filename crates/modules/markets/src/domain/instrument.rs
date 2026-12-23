//! `Instrument`: an asset of the catalog, and the filter and the pages of a list of them
//! (BAR-33 plan S2, R5, R6).

use barras_kernel::{Currency, Cursor, InstrumentId, Page, PageLimit};

use crate::domain::errors::MarketsError;
use crate::domain::instrument_class::InstrumentClass;
use crate::domain::onboarding_code::OnboardingCode;
use crate::domain::search_text::SearchText;
use crate::domain::symbol::Symbol;

/// An instrument of the catalog, as a person reads it. Its fields are public: each holds its own
/// rule, no rule binds two of them, and only the migrations write the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instrument {
    pub id: InstrumentId,
    pub symbol: Symbol,
    pub name: String,
    pub class: InstrumentClass,
    pub currency: Currency,
    /// The code of onboarding's crypto that names it; none for most.
    pub onboarding_code: Option<OnboardingCode>,
}

/// A listed instrument that a source prices, as the feed of that source needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedInstrument {
    pub id: InstrumentId,
    pub symbol: Symbol,
    pub currency: Currency,
    /// The source's name of it, such as `btcusd`.
    pub pair: String,
}

/// What a list of the catalog keeps: the instruments of the class, and those whose name or symbol
/// holds the text in any case. The default keeps every one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstrumentFilter {
    pub class: Option<InstrumentClass>,
    pub text: Option<SearchText>,
}

/// The page that a store's read makes, the read being in the list's order and of at most
/// `limit + 1` items, each of an instrument, whose id `id` gives: the first `limit`, and, when
/// the read holds one more, `next`, the last one's id.
pub fn page_of<T>(
    mut read: Vec<T>,
    limit: PageLimit,
    id: impl Fn(&T) -> InstrumentId,
) -> Result<Page<T>, MarketsError> {
    let limit = limit.get() as usize;
    let goes_on = read.len() > limit;
    read.truncate(limit);
    // An id always makes a cursor. Were one ever refused, the page must fail: without its cursor
    // it would pass for the last, and hide the instruments that follow.
    let next = read
        .last()
        .filter(|_| goes_on)
        .map(|last| Cursor::new(id(last).to_string()))
        .transpose()
        .map_err(|error| MarketsError::Unavailable(Box::new(error)))?;
    Ok(Page { items: read, next })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample;

    fn limit(value: u32) -> PageLimit {
        PageLimit::new(value).unwrap()
    }

    fn read(count: usize) -> Vec<Instrument> {
        let coin = |index| {
            sample(
                &format!("C{index}"),
                &format!("Coin{index}"),
                InstrumentClass::Crypto,
            )
        };
        (0..count).map(coin).collect()
    }

    #[test]
    fn a_read_past_the_limit_keeps_the_limit_and_points_after_the_last_kept() {
        let instruments = read(3);
        let page = page_of(instruments.clone(), limit(2), |one| one.id).unwrap();
        assert_eq!(page.items, instruments[..2]);
        let next = page.next.map(|cursor| cursor.as_str().to_owned());
        assert_eq!(next, Some(instruments[1].id.to_string()));
    }

    #[test]
    fn a_read_within_the_limit_is_the_last_page() {
        let instruments = read(2);
        let page = page_of(instruments.clone(), limit(2), |one| one.id).unwrap();
        assert_eq!(
            page,
            Page {
                items: instruments,
                next: None
            }
        );
    }
}
