//! `MovementKey`: a movement's place among its investment's (BAR-24 plan S8).

use barras_kernel::{Page, PageLimit};

use crate::domain::errors::CapitalError;
use crate::domain::movement::{Movement, MovementId};
use crate::domain::record_key::{self, RecordId, RecordKey};

/// Where a movement stands among those of its investment.
pub type MovementKey = RecordKey<MovementId>;

impl RecordId for MovementId {
    fn read(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

impl MovementKey {
    pub fn of(movement: &Movement) -> Self {
        Self::new(movement.occurred_at(), movement.id())
    }
}

/// The page that `read` makes of an investment's movements, as `record_key::page_of` says.
pub fn page_of(read: Vec<Movement>, limit: PageLimit) -> Result<Page<Movement>, CapitalError> {
    record_key::page_of(read, limit, MovementKey::of)
}

#[cfg(test)]
mod tests {
    use rust_decimal::Decimal;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::domain::movement::MovementFigures;
    use crate::domain::movement_kind::MovementKind;
    use crate::domain::quantity::UnitPrice;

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
