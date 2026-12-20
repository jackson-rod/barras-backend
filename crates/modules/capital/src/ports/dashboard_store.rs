//! `DashboardStore`, which reads what Home is put together from (BAR-22 spec §3.11; BAR-26 plan
//! S2).

use async_trait::async_trait;
use barras_kernel::UserId;
use time::Date;

use crate::domain::dashboard::StoredCapital;
use crate::domain::errors::CapitalError;
use crate::domain::periods::Periods;

/// Everything stored that Home shows. Every failure of the store is `Unavailable`.
#[async_trait]
pub trait DashboardStore: Send + Sync {
    /// What `user` holds now, what they held on each of `baselines` and the unit prices at the
    /// end of each, and their latest `ACTIVITY_LIMIT` movements, by date then by id, newest first:
    /// those of archived investments included, price updates left out. All of it is of one moment,
    /// so that no movement shows in one part and not in another.
    async fn read(
        &self,
        user: UserId,
        baselines: Periods<Date>,
    ) -> Result<StoredCapital, CapitalError>;
}
