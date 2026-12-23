//! What decides a person's star on an instrument (BAR-32 spec §3.12), a pure function that the
//! store calls inside its step, so that two stars at once cannot both pass the limit (ADR-0039).

use crate::domain::errors::MarketsError;

/// The most instruments a person stars. So the list has no cursor: it never passes the 50 items
/// of a page (ADR-0007).
pub const FAVORITE_LIMIT: usize = 50;

/// What a store holds when a person stars an instrument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held {
    /// Whether the person starred the instrument already.
    pub starred: bool,
    /// Whether the catalog lists the instrument now.
    pub listed: bool,
    /// How many instruments the person starred, delisted ones included.
    pub favorites: usize,
}

/// What a star does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Star {
    /// It is new, and is to be kept.
    New,
    /// The instrument is starred already: nothing changes.
    Kept,
}

/// What a star does to what is held. A starred instrument stays so, at the limit or delisted;
/// only a listed one takes a new star, and only under the limit.
pub fn star(held: Held) -> Result<Star, MarketsError> {
    if held.starred {
        return Ok(Star::Kept);
    }
    if !held.listed {
        return Err(MarketsError::InstrumentNotFound);
    }
    if held.favorites >= FAVORITE_LIMIT {
        return Err(MarketsError::FavoriteLimitReached);
    }
    Ok(Star::New)
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn starring(starred: bool, listed: bool, favorites: usize) -> Result<Star, &'static str> {
        let held = Held {
            starred,
            listed,
            favorites,
        };
        star(held).map_err(|error| error.code())
    }

    #[test]
    fn a_listed_instrument_takes_a_star_up_to_the_fiftieth() {
        assert_eq!(starring(false, true, 0), Ok(Star::New));
        assert_eq!(starring(false, true, 49), Ok(Star::New));
        assert_eq!(
            starring(false, true, 50),
            Err(MarketsError::FAVORITE_LIMIT_REACHED)
        );
    }

    #[test]
    fn a_starred_instrument_stays_so_at_the_limit_and_delisted() {
        assert_eq!(starring(true, true, 50), Ok(Star::Kept));
        assert_eq!(starring(true, false, 1), Ok(Star::Kept));
    }

    #[test]
    fn an_instrument_that_is_not_listed_is_not_found_whatever_the_count() {
        for favorites in [0, 50] {
            assert_eq!(
                starring(false, false, favorites),
                Err(MarketsError::INSTRUMENT_NOT_FOUND)
            );
        }
    }
}
