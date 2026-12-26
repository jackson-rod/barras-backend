//! `Places`, which says what the accounts and the investments of a person are now (BAR-50 spec §3.8;
//! BAR-51 plan R5). Capital keeps them, so the composition root bridges the two.

use async_trait::async_trait;
use barras_kernel::UserId;

use crate::domain::errors::GoalsError;
use crate::domain::place::{Place, PlaceId};

/// The places of a person. Every failure is `Unavailable`, the prices that value an investment not
/// answering among them.
#[async_trait]
pub trait Places: Send + Sync {
    /// Those of `ids` that are the person's, archived or not, in any order. An id that is not theirs
    /// is left out.
    async fn of(&self, user: UserId, ids: &[PlaceId]) -> Result<Vec<Place>, GoalsError>;
}
