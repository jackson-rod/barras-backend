//! `SnapshotStore`, where the capital of each past day lives (BAR-22 spec §3.9; BAR-25 plan S3).

use async_trait::async_trait;
use barras_kernel::UserId;
use time::Date;

use crate::domain::errors::CapitalError;
use crate::domain::valuation::InstrumentClose;

/// What one batch of people came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotBatch {
    /// The last person of the batch, after whom the next one starts; `None` when no one was left.
    pub last: Option<UserId>,
    /// The rows written, one per class and currency of a person.
    pub rows: u64,
    /// The people with a sum past what an amount holds, who have no row that day.
    pub left_out: u64,
}

/// The daily snapshots of everyone's capital. Every failure of the store is `Unavailable`.
#[async_trait]
pub trait SnapshotStore: Send + Sync {
    /// Writes, for the next people by id after `after`, or from the first, their capital as it is
    /// stored now as that of `day`: the sum of each class and currency, account balances counting
    /// in `bank`, archived accounts and investments left out. An investment that follows an
    /// instrument of `closes`, which gives none twice, counts at its quantity at that close, as
    /// `holding::value` works it out, and at its stored value when no value holds that. A person who already has a row that
    /// day keeps it and gains none, and a person whose sum in any class does not fit an amount is
    /// left out whole (BAR-25 plan R1, R2). The batch is one step: written whole or not at all.
    async fn record(
        &self,
        day: Date,
        closes: &[InstrumentClose],
        after: Option<UserId>,
    ) -> Result<SnapshotBatch, CapitalError>;
}
