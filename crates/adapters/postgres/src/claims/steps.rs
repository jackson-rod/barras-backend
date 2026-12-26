//! `ClaimSteps`: the steps that claim several ids, for their tests, which reach the crate from
//! outside and may not wait for a store that takes more than one.

use barras_kernel::UserId;
use barras_kernel::claim::{Content, Made, RecordKind};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{Claimed, ClaimsError, claiming, database, deleting};
use crate::Pools;

/// Steps that claim their ids and make or delete nothing else.
#[derive(Clone)]
pub struct ClaimSteps {
    pool: PgPool,
}

impl ClaimSteps {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }

    pub async fn claim(
        &self,
        user: UserId,
        tries: &[(Uuid, &Content)],
    ) -> Result<Made<()>, ClaimsError> {
        let (step, made) = match claiming(&self.pool, user, tries).await? {
            Claimed::First(step) => (step, Made::First(())),
            Claimed::Repeat(step) => (step, Made::Repeat(())),
        };
        step.commit().await.map_err(database)?;
        Ok(made)
    }

    pub async fn delete(
        &self,
        user: UserId,
        kind: RecordKind,
        ids: &[Uuid],
        at: OffsetDateTime,
    ) -> Result<(), ClaimsError> {
        let step = deleting(&self.pool, user, kind, ids, at).await?;
        step.commit().await.map_err(database)
    }
}
