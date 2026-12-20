//! Opening a transaction that a dropped request cannot leave open.
//!
//! sqlx counts a transaction as open once the server has answered its `BEGIN`. A future dropped
//! before that answer, as a request's is when its app closes the connection or its time runs out,
//! queues no `ROLLBACK`, and the connection goes back to the pool inside the transaction: the next
//! caller's statements run in it, refused when it is read only, and lost with the connection when it
//! is not.

use sqlx::{PgPool, PgTransaction};

/// A transaction that `statement` opens, on a connection of `pool`. The opening runs in a task of
/// its own, which ends whatever becomes of the caller: a transaction that nobody is left to take is
/// dropped there once it is open, so sqlx rolls it back.
pub(crate) async fn begin_with(
    pool: &PgPool,
    statement: &'static str,
) -> Result<PgTransaction<'static>, sqlx::Error> {
    let pool = pool.clone();
    let opening = tokio::spawn(async move { pool.begin_with(statement).await });
    // The task is never aborted, so it has no answer only when it panicked or the runtime stopped.
    opening.await.map_err(|_| sqlx::Error::WorkerCrashed)?
}
