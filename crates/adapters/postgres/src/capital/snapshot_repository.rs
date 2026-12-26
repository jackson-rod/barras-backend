//! Everyone's capital at the end of a day, in `barras.capital_snapshots` (BAR-22 spec §3.9;
//! BAR-25 plan S1, S2). One statement takes a batch of people, sums what each holds and writes it,
//! so that a run of the job asks Postgres once per thousand people, never once per person. It
//! reads each balance and value as it is stored, and no movement: the one figure it works out is that
//! of an investment whose instrument closed the day at a price, its quantity at that price
//! (ADR-0049).

use async_trait::async_trait;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::valuation::InstrumentClose;
use barras_capital::ports::{SnapshotBatch, SnapshotStore};
use barras_kernel::UserId;
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::Date;
use uuid::Uuid;

use super::database;
use crate::Pools;

/// Everyone's snapshots, on the primary pool, which holds the latest of what each person has.
#[derive(Debug, Clone)]
pub struct CapitalSnapshotRepository {
    pool: PgPool,
}

impl CapitalSnapshotRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl SnapshotStore for CapitalSnapshotRepository {
    async fn record(
        &self,
        day: Date,
        closes: &[InstrumentClose],
        after: Option<UserId>,
    ) -> Result<SnapshotBatch, CapitalError> {
        let (instruments, prices): (Vec<Uuid>, Vec<Decimal>) = closes
            .iter()
            .map(|close| (close.instrument.as_uuid(), close.price.decimal()))
            .unzip();
        // The nil id is below every person's, so the first batch starts after it.
        let after = after.map_or(Uuid::nil(), |person| person.as_uuid());
        // `people` takes each person `FOR KEY SHARE`, the lock a snapshot's foreign key takes,
        // only earlier, so that a deletion cannot land between the read and the write (BAR-97
        // spec §3.11; BAR-112 plan R5). The batch passes over a person whom a purge
        // holds, so that one long deletion does not fail the day of everyone else in it (BAR-118
        // plan R1); a purge that comes while the batch holds them passes over them, and its next
        // run deletes them with their rows.
        // The lock blocks no other write to a person: only a deletion or a change of their id.
        // `due` is who has no row of the day yet: a person's day is written once, so a class they
        // open after the first run joins the next day, not half of this one. `judged` is one person
        // at a time: a sum of 10^18 or more, or of -10^18 or less, which `amount` cannot hold and
        // which would stop the whole batch, keeps all their sums out, since a day with one class
        // missing would read as money lost. `ON CONFLICT` is for two runs at once, which the job's
        // lock keeps apart unless its connection is lost: each sees the day empty, and the second
        // adds at most a class or currency opened between the two.
        // An investment's product is `holding::value`'s: exact, then rounded once, a tie away from
        // zero, and refused at 10^18 once rounded. Without a close of its instrument the comparison
        // is null, so it falls to the stored value too. `closes` names no instrument twice, or an
        // investment would count twice.
        let batch = sqlx::query!(
            r#"WITH people AS MATERIALIZED (
                   SELECT id FROM barras.users WHERE id > $1 ORDER BY id LIMIT 1000
                   FOR KEY SHARE SKIP LOCKED
               ), due AS (
                   SELECT id FROM people
                   WHERE NOT EXISTS (
                       SELECT FROM barras.capital_snapshots AS written
                       WHERE written.user_id = people.id AND written.day = $2
                   )
               ), held AS (
                   SELECT account.user_id, 'bank' AS class, account.currency,
                          account.balance AS amount
                   FROM due JOIN barras.accounts AS account ON account.user_id = due.id
                   WHERE account.archived_at IS NULL
                   UNION ALL
                   SELECT investment.user_id, investment.class, investment.currency,
                          CASE WHEN round(investment.quantity * closed.price, 2) < 1e18
                               THEN round(investment.quantity * closed.price, 2)
                               ELSE investment.value
                          END
                   FROM due JOIN barras.investments AS investment ON investment.user_id = due.id
                   LEFT JOIN UNNEST($3::uuid[], $4::numeric[]) AS closed (instrument_id, price)
                        ON closed.instrument_id = investment.instrument_id
                   WHERE investment.archived_at IS NULL
               ), sums AS (
                   SELECT user_id, class, currency, sum(amount) AS amount
                   FROM held GROUP BY user_id, class, currency
               ), judged AS (
                   SELECT *, bool_and(amount > -1e18 AND amount < 1e18)
                                 OVER (PARTITION BY user_id) AS fits
                   FROM sums
               ), written AS (
                   INSERT INTO barras.capital_snapshots (user_id, day, class, currency, amount)
                   SELECT user_id, $2, class, currency, amount FROM judged WHERE fits
                   ON CONFLICT DO NOTHING
                   RETURNING user_id
               )
               SELECT (SELECT id FROM people ORDER BY id DESC LIMIT 1) AS last,
                      (SELECT count(*) FROM written) AS "rows!",
                      (SELECT count(DISTINCT user_id) FROM judged WHERE NOT fits) AS "left_out!""#,
            after,
            day,
            &instruments,
            &prices,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)?;
        Ok(SnapshotBatch {
            last: batch.last.map(UserId::from_uuid),
            rows: batch.rows.unsigned_abs(),
            left_out: batch.left_out.unsigned_abs(),
        })
    }
}
