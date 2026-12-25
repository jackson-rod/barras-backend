//! `Fingerprints`, the maker of the drafts' fingerprints (BAR-43 spec §3.9; BAR-49 plan R3).

use barras_kernel::UserId;

use crate::domain::draft::DraftSource;
use crate::domain::fingerprint::Fingerprint;

/// Tells one source from another under a key no one else has, and cannot fail.
pub trait Fingerprints: Send + Sync {
    /// The fingerprint of what a `source` of the person's said, `text`, in its order. Another
    /// person, another kind of source, or a text cut into other pieces makes another one. The text
    /// is outside data that may say anything of a person: it is never logged nor kept.
    fn of(&self, user: UserId, source: DraftSource, text: &[String]) -> Fingerprint;
}
