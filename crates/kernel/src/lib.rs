//! Domain model and ports shared by every layer, with no I/O.

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;

mod access;
mod auth;
mod both;
pub mod claim;
mod clock;
pub mod currencies;
mod currency;
mod entitlements;
mod error;
mod expense_category;
mod figure;
pub mod fixed_code;
mod id;
mod institution;
mod institution_group;
mod money;
mod month;
mod page;
mod person_name;
mod phone_number;
pub mod record_date;
pub mod record_key;
mod time_zone;
mod written_name;

pub use access::{AccessError, Permission, authorize};
#[cfg(any(test, feature = "testing"))]
pub use auth::FixedTokens;
pub use auth::{AccessTokenVerifier, AuthError, Principal, RefuseEveryToken, Role};
pub use both::both;
#[cfg(any(test, feature = "testing"))]
pub use clock::FixedClock;
pub use clock::{BOGOTA, Clock, SystemClock, bogota_date, bogota_midnight};
pub use currency::Currency;
pub use entitlements::{Entitlements, Feature, Plan};
pub use error::{AppError, ErrorKind, KernelError};
pub use expense_category::ExpenseCategory;
pub use figure::{Figure, FigureTooLarge};
#[cfg(any(test, feature = "testing"))]
pub use id::uuid_at;
pub use id::{InstrumentId, SessionId, UserId, parse_canonical as parse_uuid};
pub use institution::Institution;
pub use institution_group::InstitutionGroup;
pub use money::{Money, round_money};
pub use month::{Month, MonthError};
pub use page::{Cursor, Page, PageLimit, PageRequest};
pub use person_name::{PersonName, PersonNameError};
pub use phone_number::{PhoneNumber, PhoneNumberError};
pub use time_zone::{TimeZone, TimeZoneError};
pub use written_name::{WrittenNameError, written_name};

/// What `define_id!` expands to in another crate. Not part of the public API.
#[doc(hidden)]
pub mod __private {
    pub use uuid::Uuid;

    pub use crate::id::parse_canonical;
}
