//! `NoticeSignatures`, which tells RevenueCat's notices from forged ones.

use time::OffsetDateTime;

use crate::domain::errors::BillingError;

pub trait NoticeSignatures: Send + Sync {
    /// Checks `signature`, the header as it came, over `body`, the bytes as they came, comparing in
    /// constant time; its own time must be at most 5 minutes from `now`, before or after (BAR-53
    /// spec §3.4). Any other, one that cannot be read included, is `NoticeRefused`.
    fn check(&self, body: &[u8], signature: &str, now: OffsetDateTime) -> Result<(), BillingError>;
}
