//! `DeletionStore` on `barras.account_deletions` and `barras.retained_consents`, on the primary
//! pool, since each read decides a write (BAR-112 plan S17). A request and a cancel are each one
//! transaction that `live_asker` opens, and a request ends every live session of its person in it.

use async_trait::async_trait;
use barras_identity::domain::consent::ConsentVersion;
use barras_identity::domain::deletion::{self, PendingDeletion};
use barras_identity::domain::digests::RetentionDigest;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::provider::Provider;
use barras_identity::domain::session::{Asker, Revocation, SessionLifetimes};
use barras_identity::ports::{DeletionStore, Requested, RetainedConsent, RetainedProof};
use barras_kernel::UserId;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::session_repository::{live_asker, revoke_live_sessions};
use super::{StoreError, database};
use crate::Pools;

/// The deletions asked for, pending or completed, and the consents kept of each account deleted.
#[derive(Debug, Clone)]
pub struct DeletionRepository {
    pool: PgPool,
}

impl DeletionRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl DeletionStore for DeletionRepository {
    async fn request(
        &self,
        asker: Asker,
        digest: RetentionDigest,
        due_at: OffsetDateTime,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Requested, IdentityError> {
        let user = asker.user;
        let mut transaction = self.pool.begin().await.map_err(database)?;
        live_asker(&mut transaction, asker, now, lifetimes).await?;
        let pending = locked_pending(&mut transaction, user).await?;
        let requested = deletion::request(pending, due_at, now);
        write_pending(&mut transaction, user, &digest, requested).await?;
        let ended = Revocation::AccountDeletion;
        revoke_live_sessions(&mut transaction, user, ended, now, lifetimes).await?;
        let apple_linked = linked_to_apple(&mut transaction, user).await?;
        transaction.commit().await.map_err(database)?;
        Ok(Requested {
            due_at: requested.due_at,
            apple_linked,
        })
    }

    async fn cancel(
        &self,
        asker: Asker,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<bool, IdentityError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        live_asker(&mut transaction, asker, now, lifetimes).await?;
        let cancelled = sqlx::query!(
            "DELETE FROM barras.account_deletions WHERE user_id = $1 AND completed_at IS NULL",
            asker.user.as_uuid(),
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)?;
        Ok(cancelled.rows_affected() > 0)
    }

    async fn retained(
        &self,
        digest: &RetentionDigest,
    ) -> Result<Vec<RetainedProof>, IdentityError> {
        // One query: a deletion that kept no consent still comes, once, beside nulls. A consent
        // kept always has its version, which its foreign key holds.
        let rows = sqlx::query_as!(
            RetainedRow,
            r#"SELECT d.id, d.completed_at AS "deleted_at!",
                      v.name AS "version?", kept.accepted_at AS "accepted_at?"
               FROM barras.account_deletions d
               LEFT JOIN barras.retained_consents kept ON kept.user_id = d.user_id
               LEFT JOIN barras.consent_versions v ON v.id = kept.consent_version_id
               WHERE d.address_digest = $1 AND d.completed_at IS NOT NULL
               ORDER BY d.completed_at, d.id, kept.accepted_at, v.name"#,
            digest.as_bytes().as_slice(),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        proofs(rows)
    }
}

/// The deletion of `user` pending, read under its lock: the request that replaces it decides from
/// it.
async fn locked_pending(
    connection: &mut PgConnection,
    user: UserId,
) -> Result<Option<PendingDeletion>, IdentityError> {
    let row = sqlx::query_as!(
        PendingDeletionRow,
        "SELECT requested_at, due_at, warned_at FROM barras.account_deletions \
         WHERE user_id = $1 AND completed_at IS NULL FOR UPDATE",
        user.as_uuid(),
    )
    .fetch_optional(connection)
    .await
    .map_err(database)?;
    Ok(row.map(PendingDeletion::from))
}

/// Writes `pending` as the deletion of `user` pending: the row there is replaced, keeping its id,
/// or a new one is made.
async fn write_pending(
    connection: &mut PgConnection,
    user: UserId,
    digest: &RetentionDigest,
    pending: PendingDeletion,
) -> Result<(), IdentityError> {
    let row = PendingDeletionRow::from(pending);
    sqlx::query!(
        "INSERT INTO barras.account_deletions \
             (id, user_id, address_digest, requested_at, due_at, warned_at) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (user_id) WHERE completed_at IS NULL DO UPDATE SET \
             address_digest = excluded.address_digest, requested_at = excluded.requested_at, \
             due_at = excluded.due_at, warned_at = excluded.warned_at",
        Uuid::now_v7(),
        user.as_uuid(),
        digest.as_bytes().as_slice(),
        row.requested_at,
        row.due_at,
        row.warned_at,
    )
    .execute(connection)
    .await
    .map_err(database)?;
    Ok(())
}

/// Whether `user` signs in with Apple.
async fn linked_to_apple(
    connection: &mut PgConnection,
    user: UserId,
) -> Result<bool, IdentityError> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM barras.user_identities WHERE user_id = $1 AND provider = $2
           ) AS "apple_linked!""#,
        user.as_uuid(),
        Provider::Apple.as_str(),
    )
    .fetch_one(connection)
    .await
    .map_err(database)
}

/// A row of `barras.account_deletions` whose `completed_at` is empty, as a request reads and
/// writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingDeletionRow {
    requested_at: OffsetDateTime,
    due_at: OffsetDateTime,
    warned_at: Option<OffsetDateTime>,
}

impl From<PendingDeletion> for PendingDeletionRow {
    fn from(pending: PendingDeletion) -> Self {
        Self {
            requested_at: pending.requested_at,
            due_at: pending.due_at,
            warned_at: pending.warned_at,
        }
    }
}

impl From<PendingDeletionRow> for PendingDeletion {
    fn from(row: PendingDeletionRow) -> Self {
        Self {
            requested_at: row.requested_at,
            due_at: row.due_at,
            warned_at: row.warned_at,
        }
    }
}

/// A completed deletion beside one of the consents it kept, or beside nulls when it kept none.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RetainedRow {
    id: Uuid,
    deleted_at: OffsetDateTime,
    version: Option<String>,
    accepted_at: Option<OffsetDateTime>,
}

/// The proofs that `rows` hold, in their order: the rows of one deletion follow each other.
fn proofs(rows: Vec<RetainedRow>) -> Result<Vec<RetainedProof>, IdentityError> {
    let mut proofs: Vec<(Uuid, RetainedProof)> = Vec::new();
    for row in rows {
        let consent = row
            .version
            .zip(row.accepted_at)
            .map(|(version, accepted_at)| retained_consent(&version, accepted_at))
            .transpose()?;
        match proofs.last_mut() {
            Some((id, proof)) if *id == row.id => proof.consents.extend(consent),
            _ => proofs.push((
                row.id,
                RetainedProof {
                    deleted_at: row.deleted_at,
                    consents: consent.into_iter().collect(),
                },
            )),
        }
    }
    Ok(proofs.into_iter().map(|(_, proof)| proof).collect())
}

fn retained_consent(
    version: &str,
    accepted_at: OffsetDateTime,
) -> Result<RetainedConsent, IdentityError> {
    let unreadable = |_| StoreError::Unreadable {
        table: "consent_versions",
    };
    Ok(RetainedConsent {
        version: ConsentVersion::parse(version).map_err(unreadable)?,
        accepted_at,
    })
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::Duration;

    use super::*;

    fn at(seconds: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000 + seconds).unwrap()
    }

    fn consent(version: &str, accepted_at: OffsetDateTime) -> RetainedConsent {
        RetainedConsent {
            version: ConsentVersion::parse(version).unwrap(),
            accepted_at,
        }
    }

    /// The rows the query answers for `proofs`, each with its deletion's id.
    fn rows_of(proofs: &[(Uuid, RetainedProof)]) -> Vec<RetainedRow> {
        let mut rows = Vec::new();
        for (id, proof) in proofs {
            let row = |version, accepted_at| RetainedRow {
                id: *id,
                deleted_at: proof.deleted_at,
                version,
                accepted_at,
            };
            if proof.consents.is_empty() {
                rows.push(row(None, None));
            }
            for kept in &proof.consents {
                let version = Some(kept.version.as_str().to_owned());
                rows.push(row(version, Some(kept.accepted_at)));
            }
        }
        rows
    }

    #[test]
    fn a_pending_deletion_round_trips_through_its_row() {
        for warned_at in [None, Some(at(60))] {
            let pending = PendingDeletion {
                requested_at: at(0),
                due_at: at(0) + Duration::days(30),
                warned_at,
            };
            let row = PendingDeletionRow::from(pending);
            assert_eq!(
                (row.requested_at, row.due_at, row.warned_at),
                (at(0), at(0) + Duration::days(30), warned_at)
            );
            assert_eq!(PendingDeletion::from(row), pending);
        }
    }

    #[test]
    fn proofs_round_trip_through_their_rows_each_deletion_whole_and_in_order() {
        let kept = [
            (
                Uuid::from_u128(2),
                RetainedProof {
                    deleted_at: at(100),
                    consents: Vec::new(),
                },
            ),
            (
                Uuid::from_u128(1),
                RetainedProof {
                    deleted_at: at(200),
                    consents: vec![consent("draft-1", at(10)), consent("draft-2", at(50))],
                },
            ),
            (
                Uuid::from_u128(3),
                RetainedProof {
                    deleted_at: at(200),
                    consents: vec![consent("draft-1", at(20))],
                },
            ),
        ];
        let rows = rows_of(&kept);
        assert_eq!(rows.len(), 4);

        let read = proofs(rows).unwrap();

        let expected: Vec<_> = kept.into_iter().map(|(_, proof)| proof).collect();
        assert_eq!(read, expected);
        assert_eq!(proofs(Vec::new()).unwrap(), Vec::new());
    }

    #[test]
    fn a_kept_consent_whose_version_has_no_readable_name_is_unreadable() {
        let row = RetainedRow {
            id: Uuid::from_u128(1),
            deleted_at: at(100),
            version: Some("Draft 1".to_owned()),
            accepted_at: Some(at(10)),
        };

        let error = proofs(vec![row]).unwrap_err();

        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("a row of barras.consent_versions cannot be read")
        );
    }
}
