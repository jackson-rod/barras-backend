//! `MovementKey`: a movement's place among its investment's, by its instant and then its id
//! (BAR-24 plan S8).

use barras_kernel::{Cursor, KernelError, Page, PageLimit};
use thiserror::Error;
use time::OffsetDateTime;

use crate::domain::errors::CapitalError;
use crate::domain::movement::{Movement, MovementId};
use crate::domain::movement_date::is_in_range;

/// The nanoseconds in a microsecond.
const NANOSECONDS: i128 = 1_000;

/// Where a movement stands among those of its investment: in order of instant, and of id at one
/// instant. It is the order of the replay and of the list, whose cursor it is written into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct MovementKey {
    // Declared first, since the derived order compares the fields as they stand.
    occurred_at: OffsetDateTime,
    id: MovementId,
}

/// The text is not a cursor that `MovementKey::encode` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a movement's cursor is its instant in microseconds and its id")]
pub struct MovementKeyError;

impl MovementKey {
    /// The instant is cut to the microsecond, which is what the cursor and Postgres keep.
    pub fn new(occurred_at: OffsetDateTime, id: MovementId) -> Self {
        Self {
            occurred_at: occurred_at.truncate_to_microsecond(),
            id,
        }
    }

    pub fn of(movement: &Movement) -> Self {
        Self::new(movement.occurred_at(), movement.id())
    }

    pub fn occurred_at(self) -> OffsetDateTime {
        self.occurred_at
    }

    pub fn id(self) -> MovementId {
        self.id
    }

    /// `<Unix microseconds in decimal>_<movement id>`, with a `-` before the number of a date
    /// before 1970.
    pub fn encode(self) -> Result<Cursor, KernelError> {
        let microseconds = self.occurred_at.unix_timestamp_nanos() / NANOSECONDS;
        Cursor::new(format!("{microseconds}_{}", self.id))
    }

    /// Reads what `encode` writes and refuses any other text. The movement may be gone: its place
    /// is still one. An instant no movement may have is refused, since a forged one could lie
    /// before what Postgres can hold.
    pub fn decode(text: &str) -> Result<Self, MovementKeyError> {
        let (microseconds, id) = text.split_once('_').ok_or(MovementKeyError)?;
        let microseconds: i64 = microseconds.parse().map_err(|_| MovementKeyError)?;
        let occurred_at =
            OffsetDateTime::from_unix_timestamp_nanos(i128::from(microseconds) * NANOSECONDS)
                .map_err(|_| MovementKeyError)?;
        let key = Self::new(
            occurred_at,
            MovementId::parse(id).map_err(|_| MovementKeyError)?,
        );
        // `parse` takes `+1`, `01` and `-0` too, which `encode` never writes.
        let is_ours = key.encode().is_ok_and(|cursor| cursor.as_str() == text);
        if is_ours && is_in_range(occurred_at) {
            Ok(key)
        } else {
            Err(MovementKeyError)
        }
    }
}

/// The page that `read` makes: an investment's movements from where the page starts, newest first,
/// one more than `limit` of them when another page follows.
pub fn page_of(mut read: Vec<Movement>, limit: PageLimit) -> Result<Page<Movement>, CapitalError> {
    let limit = limit.get() as usize;
    let goes_on = read.len() > limit;
    read.truncate(limit);
    // A key always makes a cursor. Were one ever refused, the page must fail: without its cursor
    // it would pass for the last, and hide the movements that follow.
    let next = read
        .last()
        .filter(|_| goes_on)
        .map(|last| MovementKey::of(last).encode())
        .transpose()
        .map_err(|error| CapitalError::Unavailable(Box::new(error)))?;
    Ok(Page { items: read, next })
}

#[cfg(test)]
mod tests {
    use rust_decimal::Decimal;
    use time::Duration;

    use super::*;
    use crate::domain::movement::MovementFigures;
    use crate::domain::movement_kind::MovementKind;
    use crate::domain::quantity::UnitPrice;

    const ID: &str = "01a28818-3aaf-72c3-88d2-bee735a927e3";
    const LATER_ID: &str = "01a28818-3aaf-72c3-88d2-bee735a927e4";

    fn key(microseconds: i64, id: &str) -> MovementKey {
        MovementKey::new(
            OffsetDateTime::UNIX_EPOCH + Duration::microseconds(microseconds),
            MovementId::parse(id).unwrap(),
        )
    }

    #[test]
    fn a_key_is_written_as_its_microseconds_and_its_id_and_read_back() {
        for microseconds in [0, 1, 1_797_681_600_123_456, -1, -2_208_970_800_000_000] {
            let key = key(microseconds, ID);
            let cursor = key.encode().unwrap();
            assert_eq!(cursor.as_str(), format!("{microseconds}_{ID}"));
            assert_eq!(MovementKey::decode(cursor.as_str()), Ok(key));
        }
    }

    #[test]
    fn a_key_holds_its_instant_cut_to_the_microsecond() {
        for (nanoseconds, microseconds) in [(1_999, 1), (-1, -1), (-1_000, -1)] {
            let at = OffsetDateTime::UNIX_EPOCH + Duration::nanoseconds(nanoseconds);
            let id = MovementId::parse(ID).unwrap();
            assert_eq!(MovementKey::new(at, id), key(microseconds, ID));
        }
        assert_eq!(
            key(7, ID).occurred_at(),
            OffsetDateTime::UNIX_EPOCH + Duration::microseconds(7)
        );
        assert_eq!(key(7, ID).id().to_string(), ID);
    }

    #[test]
    fn keys_stand_in_order_of_instant_and_then_of_id() {
        assert!(key(1, LATER_ID) < key(2, ID));
        assert!(key(1, ID) < key(1, LATER_ID));
        assert!(key(-1, LATER_ID) < key(0, ID));
    }

    #[test]
    fn any_other_text_is_refused() {
        let malformed = [
            String::new(),
            "_".to_owned(),
            ID.to_owned(),
            "0".to_owned(),
            "0_".to_owned(),
            format!("_{ID}"),
            format!("0-{ID}"),
            format!("0__{ID}"),
            format!("0_{ID}_"),
            format!("0_{ID}0"),
            format!("0_{}", ID.to_uppercase()),
            format!("0_{}", ID.replace('-', "")),
            format!(" 0_{ID}"),
            format!("+1_{ID}"),
            format!("-0_{ID}"),
            format!("01_{ID}"),
            format!("--1_{ID}"),
            format!("1.5_{ID}"),
            format!("0x1_{ID}"),
            // Past what 64 bits hold, and within them but past the years `time` holds.
            format!("9223372036854775808_{ID}"),
            format!("9223372036854775807_{ID}"),
        ];
        for text in malformed {
            assert_eq!(MovementKey::decode(&text), Err(MovementKeyError), "{text}");
        }
    }

    #[test]
    fn an_instant_before_1900_in_bogota_is_refused() {
        for microseconds in [-2_208_970_800_000_001_i64, -300_000_000_000_000_000] {
            let text = format!("{microseconds}_{ID}");
            assert_eq!(MovementKey::decode(&text), Err(MovementKeyError), "{text}");
        }
    }

    /// A price at each of `microseconds`.
    fn movements(microseconds: &[i64]) -> Vec<Movement> {
        let figures = MovementFigures::Price {
            unit_price: UnitPrice::new(Decimal::TEN).unwrap(),
        };
        microseconds
            .iter()
            .map(|&at| {
                let at = OffsetDateTime::UNIX_EPOCH + Duration::microseconds(at);
                Movement::new(
                    MovementId::generate(),
                    MovementKind::PriceUpdate,
                    at,
                    figures,
                )
                .unwrap()
            })
            .collect()
    }

    #[test]
    fn a_movement_s_key_is_its_instant_and_its_id() {
        let movement = movements(&[7])[0];
        let key = MovementKey::of(&movement);
        assert_eq!(
            (key.occurred_at(), key.id()),
            (movement.occurred_at(), movement.id())
        );
    }

    #[test]
    fn up_to_the_limit_of_movements_are_the_last_page() {
        let limit = PageLimit::new(2).unwrap();
        for read in [movements(&[]), movements(&[9]), movements(&[9, 8])] {
            let page = page_of(read.clone(), limit).unwrap();
            assert_eq!((page.items, page.next), (read, None));
        }
    }

    #[test]
    fn one_movement_past_the_limit_is_left_to_the_next_page() {
        let read = movements(&[9, 8, 7]);
        let page = page_of(read.clone(), PageLimit::new(2).unwrap()).unwrap();
        assert_eq!(page.items, read[..2]);
        // The last one on this page: the next starts after it.
        assert_eq!(page.next, Some(MovementKey::of(&read[1]).encode().unwrap()));
    }
}
