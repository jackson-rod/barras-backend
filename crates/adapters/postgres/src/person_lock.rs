//! The namespaces of every advisory lock of ours, and the lock of one person within one of them,
//! by which a store counts what the person has before it adds to it; and the lock of a namespace
//! whole; and the hold of the person's own row, which keeps a write and the purge apart.

use barras_kernel::UserId;
use sqlx::{PgConnection, PgPool, Postgres};

/// The first key of a lock of Postgres's two-key form, `(int4, int4)`: four letters of ASCII, so
/// that no lock meets one of another namespace. All of ours are here, and the compiler refuses two
/// of one value. sqlx's migration lock takes the one-key form, whose keys Postgres keeps apart from
/// the two-key form's (BAR-23 plan S4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub(crate) enum Namespace {
    /// The jobs of `barras-ingest`, whose second key is the hash of a job's name
    /// (`ingest::locks`). The others' is the person's key.
    Jobs = i32::from_be_bytes(*b"BARR"),
    /// A create of an account.
    Accounts = i32::from_be_bytes(*b"ACCT"),
    /// A create of an investment.
    Investments = i32::from_be_bytes(*b"INVS"),
    /// A create of a category of the person's own.
    Categories = i32::from_be_bytes(*b"CATS"),
    /// A reading of a source, which makes a draft.
    Drafts = i32::from_be_bytes(*b"DRFT"),
    /// A create or an edit of a goal, or the deletion of a contribution, any of which may leave the
    /// person one more active goal.
    Goals = i32::from_be_bytes(*b"GOAL"),
    /// A record of a transaction that starts a repetition.
    Repetitions = i32::from_be_bytes(*b"REPT"),
    /// A star on an instrument.
    Favorites = i32::from_be_bytes(*b"FAVS"),
    /// A create of a list or of a price alert, or an edit that turns an alert on again.
    StockTracker = i32::from_be_bytes(*b"TRCK"),
    /// A replacement of the ranking of the trends, which is of no person: `lock_whole` takes it.
    Trends = i32::from_be_bytes(*b"TRND"),
}

impl Namespace {
    pub(crate) const fn key(self) -> i32 {
        self as i32
    }
}

/// Locks `user` under `namespace` until the transaction ends: a write then counts what the person
/// has once no other write of the same kind can add to it.
pub(crate) async fn lock_person(
    connection: &mut PgConnection,
    namespace: Namespace,
    user: UserId,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "SELECT pg_advisory_xact_lock($1, $2)",
        namespace.key(),
        person_key(user),
    )
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Holds the row of `user` until the transaction ends, before a write touches anything of theirs,
/// and says whether they are there. The purge holds a person first too, then reaches what is theirs:
/// it passes over one held here, and one it holds makes the write wait with nothing the purge
/// needs.
pub(crate) async fn hold_person(
    connection: &mut PgConnection,
    user: UserId,
) -> Result<bool, sqlx::Error> {
    let held = sqlx::query!(
        "SELECT id FROM barras.users WHERE id = $1 FOR KEY SHARE",
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await?;
    Ok(held.is_some())
}

/// Holds the row of `user` as `hold_person` does, but waits for no purge: false says that one holds
/// them, or that they are gone. For a job, which serves everyone and comes back later.
pub(crate) async fn hold_person_unless_purged(
    connection: &mut PgConnection,
    user: UserId,
) -> Result<bool, sqlx::Error> {
    let held = sqlx::query!(
        "SELECT id FROM barras.users WHERE id = $1 FOR KEY SHARE SKIP LOCKED",
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await?;
    Ok(held.is_some())
}

/// Locks all that `namespace` guards until the transaction ends, for a write that is of no person.
pub(crate) async fn lock_whole(
    connection: &mut PgConnection,
    namespace: Namespace,
) -> Result<(), sqlx::Error> {
    sqlx::query!("SELECT pg_advisory_xact_lock($1, 0)", namespace.key())
        .execute(&mut *connection)
        .await?;
    Ok(())
}

/// The second key of a person's lock: the last four bytes of their id, big-endian, which are
/// random in a UUID v7. Two people who share them only wait for each other.
fn person_key(user: UserId) -> i32 {
    let [.., a, b, c, d] = *user.as_uuid().as_bytes();
    i32::from_be_bytes([a, b, c, d])
}

/// A step that holds the person before anything else, and whether they are there.
pub(crate) async fn step_holding(
    pool: &PgPool,
    user: UserId,
) -> Result<(sqlx::Transaction<'static, Postgres>, bool), sqlx::Error> {
    let mut step = pool.begin().await?;
    let is_there = hold_person(&mut step, user).await?;
    Ok((step, is_there))
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    // Pinned: every instance must take the same locks, whatever its version.
    #[test]
    fn each_namespace_is_its_four_letters() {
        for (namespace, key) in [
            (Namespace::Jobs, 0x4241_5252),
            (Namespace::Accounts, 0x4143_4354),
            (Namespace::Investments, 0x494E_5653),
            (Namespace::Categories, 0x4341_5453),
            (Namespace::Drafts, 0x4452_4654),
            (Namespace::Goals, 0x474F_414C),
            (Namespace::Repetitions, 0x5245_5054),
            (Namespace::Favorites, 0x4641_5653),
            (Namespace::StockTracker, 0x5452_434B),
            (Namespace::Trends, 0x5452_4E44),
        ] {
            assert_eq!(namespace.key(), key, "{namespace:?}");
        }
    }

    #[test]
    fn the_person_s_key_is_the_last_four_bytes_of_their_id_big_endian() {
        let keys = [
            (0x0190_0000_0000_7000_8000_0000_0000_0001, 1),
            (0x0190_0000_0000_7000_8000_0000_0102_0304, 0x0102_0304),
            (0x0190_0000_0000_7000_8000_0000_ffff_ffff, -1),
            (0x0190_0000_0000_7000_8000_0000_8000_0000, i32::MIN),
            (0x0190_0000_0000_7000_8000_ffff_0000_0000, 0),
        ];
        for (id, key) in keys {
            let user = UserId::from_uuid(Uuid::from_u128(id));
            assert_eq!(person_key(user), key, "{id:x}");
        }
    }
}
