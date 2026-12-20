//! `DeletionTrail`, where what a person deletes leaves a trace.

use barras_kernel::UserId;

use crate::domain::passkey::PasskeyId;

/// Something a person deleted, by its ids alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeletionFact {
    PasskeyRemoved { user: UserId, passkey: PasskeyId },
}

/// The trail of the deletions, which outlives the rows they delete (BAR-97 spec §3.11). It has no
/// answer: what it tells of has happened already, so a trail that fails fails no request.
pub trait DeletionTrail: Send + Sync {
    fn record(&self, fact: DeletionFact);
}
