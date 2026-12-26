//! `DeletionStore` and the job's `PurgeStore` on `barras.account_deletions` and
//! `barras.retained_consents`, on the primary pool, since each read decides a write (BAR-112 plan
//! S17). A request and a cancel are each one transaction that `live_asker` opens, and a request
//! ends every live session of its person in it. A purge is one transaction that takes the person
//! first, then their deletion, as a request and a cancel do, so that of a purge and either one goes
//! whole before the other.

use async_trait::async_trait;
use barras_identity::domain::consent::ConsentVersion;
use barras_identity::domain::deletion::{self, PendingDeletion};
use barras_identity::domain::digests::RetentionDigest;
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::provider::Provider;
use barras_identity::domain::session::{Asker, Revocation, SessionLifetimes};
use barras_identity::ports::{
    DeletionStore, DueDeletion, Purge, PurgeStore, Requested, RetainedConsent, RetainedProof,
    UnwarnedDeletion, Warned,
};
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

#[async_trait]
impl PurgeStore for DeletionRepository {
    async fn unwarned(
        &self,
        after: Option<(OffsetDateTime, UserId)>,
        limit: u16,
    ) -> Result<Vec<UnwarnedDeletion>, IdentityError> {
        // The first page starts at a key before every other, rather than behind an
        // `$1 IS NULL OR`, which would keep the comparison out of the partial index.
        let rows = sqlx::query_as!(
            UnwarnedRow,
            "SELECT d.user_id, u.email, d.requested_at, d.due_at
             FROM barras.account_deletions d
             JOIN barras.users u ON u.id = d.user_id
             WHERE d.completed_at IS NULL AND d.warned_at IS NULL
               AND (d.requested_at, d.user_id)
                   > (COALESCE($1, '-infinity'::timestamptz),
                      COALESCE($2, '00000000-0000-0000-0000-000000000000'::uuid))
             ORDER BY d.requested_at, d.user_id
             LIMIT $3",
            after.map(|(requested_at, _)| requested_at),
            after.map(|(_, user)| user.as_uuid()),
            i64::from(limit),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter().map(UnwarnedDeletion::try_from).collect()
    }

    async fn mark_warned(&self, warned: Warned) -> Result<bool, IdentityError> {
        // A request made again or cancelled since the read changed the row, or removed it: the
        // warning named a time that is no longer the deletion's, so the next run warns again.
        let marked = sqlx::query!(
            "UPDATE barras.account_deletions SET warned_at = $4, due_at = $5
             WHERE user_id = $1 AND completed_at IS NULL AND requested_at = $2 AND due_at = $3",
            warned.user.as_uuid(),
            warned.requested_at,
            warned.due_at,
            warned.at,
            warned.new_due_at,
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(marked.rows_affected() > 0)
    }

    async fn due(
        &self,
        now: OffsetDateTime,
        after: Option<(OffsetDateTime, UserId)>,
        limit: u16,
    ) -> Result<Vec<DueDeletion>, IdentityError> {
        // `deletion::may_go` in SQL: due, and warned or asked for `UNWARNED_GRACE` ago, which
        // comes as a bound time so that the grace is written once, in the domain.
        let rows = sqlx::query_as!(
            DueRow,
            r#"SELECT user_id, due_at, warned_at IS NOT NULL AS "warned!"
               FROM barras.account_deletions
               WHERE completed_at IS NULL AND due_at <= $1
                 AND (warned_at IS NOT NULL OR requested_at <= $2)
                 AND (due_at, user_id)
                     > (COALESCE($3, '-infinity'::timestamptz),
                        COALESCE($4, '00000000-0000-0000-0000-000000000000'::uuid))
               ORDER BY due_at, user_id
               LIMIT $5"#,
            now,
            now.saturating_sub(deletion::UNWARNED_GRACE),
            after.map(|(due_at, _)| due_at),
            after.map(|(_, user)| user.as_uuid()),
            i64::from(limit),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        Ok(rows.into_iter().map(DueDeletion::from).collect())
    }

    async fn purge(&self, user: UserId, now: OffsetDateTime) -> Result<Purge, IdentityError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        // A ceiling for a person with a pathological number of rows; the pool's 5 seconds hold
        // every other statement (BAR-112 plan S7).
        sqlx::query!("SET LOCAL statement_timeout = '30s'")
            .execute(&mut *transaction)
            .await
            .map_err(database)?;
        // Whoever holds the person, a sign-in, a checked write of identity or a capital write by
        // its foreign key, is let finish: the next run finds the deletion still due.
        let Some(email) = sqlx::query_scalar!(
            "SELECT email FROM barras.users WHERE id = $1 FOR UPDATE SKIP LOCKED",
            user.as_uuid(),
        )
        .fetch_optional(&mut *transaction)
        .await
        .map_err(database)?
        else {
            return Ok(Purge::Passed);
        };
        // A request and a cancel take the person before the deletion, so the deletion read here
        // under the person's lock is the last word: one cancelled, made again or moved later
        // since the job read it stays.
        let Some(pending) = locked_pending(&mut transaction, user).await? else {
            return Ok(Purge::NotDue);
        };
        if !deletion::may_go(&pending, now) {
            return Ok(Purge::NotDue);
        }
        let address =
            EmailAddress::parse(&email).map_err(|_| StoreError::Unreadable { table: "users" })?;
        sqlx::query!(
            "INSERT INTO barras.retained_consents (user_id, consent_version_id, accepted_at)
             SELECT user_id, consent_version_id, accepted_at
             FROM barras.user_consents WHERE user_id = $1",
            user.as_uuid(),
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        // RevenueCat is asked to forget them later, by a job that this row alone tells whom: here,
        // so that no account goes without it, and with nothing that says whose it was. Nor when: the
        // time would meet `completed_at` of the deletion, which names the person (BAR-54 plan R11).
        sqlx::query!(
            "INSERT INTO barras.billing_removals (customer_id)
             SELECT customer_id FROM barras.billing_customers WHERE user_id = $1",
            user.as_uuid(),
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        // Every foreign key into the person's rows cascades (`int_cascade`), so this one
        // statement deletes them all.
        sqlx::query!("DELETE FROM barras.users WHERE id = $1", user.as_uuid())
            .execute(&mut *transaction)
            .await
            .map_err(database)?;
        sqlx::query!(
            "UPDATE barras.account_deletions SET completed_at = $2
             WHERE user_id = $1 AND completed_at IS NULL",
            user.as_uuid(),
            now,
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)?;
        Ok(Purge::Deleted {
            address,
            warned: pending.warned_at.is_some(),
        })
    }
}

/// The deletion of `user` pending, read under its lock: the request that replaces it, or the
/// purge that completes it, decides from it.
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

/// A deletion to warn, as the job reads it, with its person's address.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UnwarnedRow {
    user_id: Uuid,
    email: String,
    requested_at: OffsetDateTime,
    due_at: OffsetDateTime,
}

impl TryFrom<UnwarnedRow> for UnwarnedDeletion {
    type Error = IdentityError;

    fn try_from(row: UnwarnedRow) -> Result<Self, Self::Error> {
        Ok(Self {
            user: UserId::from_uuid(row.user_id),
            address: EmailAddress::parse(&row.email)
                .map_err(|_| StoreError::Unreadable { table: "users" })?,
            requested_at: row.requested_at,
            due_at: row.due_at,
        })
    }
}

/// A deletion that may go, as the job reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DueRow {
    user_id: Uuid,
    due_at: OffsetDateTime,
    warned: bool,
}

impl From<DueRow> for DueDeletion {
    fn from(row: DueRow) -> Self {
        Self {
            user: UserId::from_uuid(row.user_id),
            due_at: row.due_at,
            warned: row.warned,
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

    #[test]
    fn a_deletion_to_warn_reads_from_its_row_and_an_unreadable_address_is_unreadable() {
        let row = UnwarnedRow {
            user_id: Uuid::from_u128(1),
            email: "ana@example.com".to_owned(),
            requested_at: at(0),
            due_at: at(0) + Duration::days(30),
        };

        let read = UnwarnedDeletion::try_from(row.clone()).unwrap();

        let expected = UnwarnedDeletion {
            user: UserId::from_uuid(Uuid::from_u128(1)),
            address: EmailAddress::parse("ana@example.com").unwrap(),
            requested_at: at(0),
            due_at: at(0) + Duration::days(30),
        };
        assert_eq!(read, expected);
        let unreadable = UnwarnedRow {
            email: "not an address".to_owned(),
            ..row
        };
        let error = UnwarnedDeletion::try_from(unreadable).unwrap_err();
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("a row of barras.users cannot be read")
        );
    }

    #[test]
    fn a_deletion_that_may_go_reads_from_its_row() {
        for warned in [false, true] {
            let row = DueRow {
                user_id: Uuid::from_u128(1),
                due_at: at(30),
                warned,
            };

            let expected = DueDeletion {
                user: UserId::from_uuid(Uuid::from_u128(1)),
                due_at: at(30),
                warned,
            };
            assert_eq!(DueDeletion::from(row), expected);
        }
    }
}
