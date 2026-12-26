//! The place of a dated record among its like, the kernel's, with capital's error for the page that
//! cannot be made (BAR-24 plan S8).

use barras_kernel::record_key;
use barras_kernel::{Page, PageLimit};

use crate::domain::errors::CapitalError;

pub use barras_kernel::record_key::{Keyed, RecordId, RecordKey};

/// The page that `read` makes, as the kernel's `page_of` says.
pub fn page_of<T: Keyed<Id>, Id: RecordId>(
    read: Vec<T>,
    limit: PageLimit,
) -> Result<Page<T>, CapitalError> {
    record_key::page_of(read, limit).map_err(|error| CapitalError::Unavailable(Box::new(error)))
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;
    use crate::domain::movement::MovementId;

    struct Dated(MovementId);

    impl Keyed<MovementId> for Dated {
        fn key(&self) -> RecordKey<MovementId> {
            RecordKey::new(datetime!(2026-12-24 12:00 UTC), self.0)
        }
    }

    #[test]
    fn a_page_goes_on_from_its_last_record() {
        let read = || [MovementId::generate(), MovementId::generate()].map(Dated);
        let limit = PageLimit::new(1).unwrap();
        let read = Vec::from(read());
        let last = read[0].key().encode().unwrap();
        assert_eq!(page_of(read, limit).unwrap().next, Some(last));
    }
}
