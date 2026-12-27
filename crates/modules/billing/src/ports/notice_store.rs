//! `NoticeStore`, which remembers the notices handled.

use async_trait::async_trait;
use time::OffsetDateTime;

use crate::domain::errors::BillingError;
use crate::domain::external_text::{NoticeId, NoticeKind};

/// The id and the type of each notice handled, and nothing else of it.
#[async_trait]
pub trait NoticeStore: Send + Sync {
    async fn is_handled(&self, id: &NoticeId) -> Result<bool, BillingError>;

    /// Keeps a notice once all it asked for is done. Two of the same at once both arrive here, so
    /// one kept already is no error, and stays as it is (BAR-54 plan R8).
    async fn keep(
        &self,
        id: &NoticeId,
        kind: &NoticeKind,
        at: OffsetDateTime,
    ) -> Result<(), BillingError>;

    /// Deletes the notices kept before `before`, and answers how many.
    async fn prune(&self, before: OffsetDateTime) -> Result<u64, BillingError>;
}
