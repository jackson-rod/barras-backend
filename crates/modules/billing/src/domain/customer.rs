//! `CustomerId`, by which RevenueCat knows a person, and `Customer`, whose it is.

use std::fmt;

use barras_kernel::UserId;
use thiserror::Error;
use uuid::{Builder, Uuid};

/// A random UUID version 4, made for RevenueCat alone, so that it learns no id of ours (BAR-53
/// spec §3.3). Whoever holds one can read and take that person's purchases, so it is treated as a
/// credential: `Debug` hides it, it has no `Display`, and only `expose` hands it over, to the
/// adapters and to its owner (BAR-54 plan R8c).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CustomerId(Uuid);

/// Why a value is not a customer's id. It names the rule broken, never the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CustomerIdError {
    #[error("a customer's id is a UUID in its hyphenated lower-case form")]
    NotAUuid,
    #[error("a customer's id is a UUID version 4")]
    NotVersion4,
}

impl CustomerId {
    /// The id made of 16 random bytes, whose version and variant bits are set over them.
    pub const fn from_random_bytes(bytes: [u8; 16]) -> Self {
        Self(Builder::from_random_bytes(bytes).into_uuid())
    }

    pub fn from_uuid(uuid: Uuid) -> Result<Self, CustomerIdError> {
        if uuid.get_version_num() == 4 {
            Ok(Self(uuid))
        } else {
            Err(CustomerIdError::NotVersion4)
        }
    }

    /// Reads the one spelling an id has: 36 characters, hyphenated, lower case.
    pub fn parse(text: &str) -> Result<Self, CustomerIdError> {
        let uuid = barras_kernel::parse_uuid(text).map_err(|_| CustomerIdError::NotAUuid)?;
        Self::from_uuid(uuid)
    }

    /// The id itself, for the store, for RevenueCat and for the person it is of.
    pub const fn expose(&self) -> Uuid {
        self.0
    }
}

impl fmt::Debug for CustomerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CustomerId(******)")
    }
}

/// A person who has an id at RevenueCat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Customer {
    pub user: UserId,
    pub id: CustomerId,
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

    #[test]
    fn random_bytes_make_a_uuid_version_4_that_reads_back() {
        let id = CustomerId::from_random_bytes([0xff; 16]);

        assert_eq!(id.expose().get_version_num(), 4);
        assert_eq!(CustomerId::parse(&id.expose().to_string()), Ok(id));
        assert_eq!(CustomerId::from_uuid(id.expose()), Ok(id));
    }

    #[test]
    fn only_the_canonical_text_of_a_version_4_is_an_id() {
        assert!(CustomerId::parse(TEXT).is_ok());
        for text in ["", "$RCAnonymousID:87c6049c", &TEXT.to_uppercase()] {
            assert_eq!(CustomerId::parse(text), Err(CustomerIdError::NotAUuid));
        }
        // Ours are version 7: a person's id is never a customer's.
        let user = UserId::generate();
        assert_eq!(
            CustomerId::parse(&user.to_string()),
            Err(CustomerIdError::NotVersion4)
        );
    }

    #[test]
    fn debug_hides_the_id_of_a_customer_too() {
        let id = CustomerId::parse(TEXT).unwrap();
        let customer = Customer {
            user: UserId::generate(),
            id,
        };

        assert_eq!(format!("{id:?}"), "CustomerId(******)");
        assert!(!format!("{customer:?}").contains(TEXT));
    }
}
