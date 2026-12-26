//! What people asked to repeat every month, in `barras.repetitions` (BAR-43 spec §3.17; BAR-115
//! plan R2 to R9). Every statement but the job's `due` names the person's id beside the
//! repetition's, and every time it writes is the one the use case's clock gave.
//!
//! Each write is one transaction of the database. It holds the person first, as the purge does,
//! then locks the repetition's row, then the accounts, then the category, and decides with the
//! domain's functions on what it then holds. A record by hand that starts a repetition
//! (`start_repetition`) locks no row of one: it takes the person's advisory lock last, once it holds
//! its accounts and its category, and no step takes a lock another waits for after that one. The
//! archive of an account locks the account alone.

use async_trait::async_trait;
use barras_capital::domain::account::AccountId;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::category_choice::CategoryChoice;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::limits;
use barras_capital::domain::note::Note;
use barras_capital::domain::repetition::{
    DueRepetition, Repetition, RepetitionDay, RepetitionDetails, RepetitionId, RepetitionState,
};
use barras_capital::domain::transaction::{Transaction, TransactionId};
use barras_capital::ports::{RepetitionStep, RepetitionStore};
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{Currency, TimeZone, UserId};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use time::{Date, OffsetDateTime, PrimitiveDateTime};
use uuid::Uuid;

use super::account_repository::{locked_account, locked_account_or_archived};
use super::transaction_repository::{category, hold_category, record_repeated};
use super::{StoreError, database, holding_person};
use crate::Pools;
use crate::person_lock::{Namespace, hold_person_unless_purged, lock_person};

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "repetitions";

/// How many due ones the job is handed at once.
const DUE_AT_ONCE: i64 = 1_000;

/// Everyone's repetitions, on the primary pool.
#[derive(Debug, Clone)]
pub struct CapitalRepetitionRepository {
    pool: PgPool,
}

impl CapitalRepetitionRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl RepetitionStore for CapitalRepetitionRepository {
    async fn list(&self, user: UserId) -> Result<Vec<Repetition>, CapitalError> {
        let read = sqlx::query!(
            r#"SELECT r.id, r.account_id, r.kind, r.amount, r.category_code, r.category_id, r.note,
                      r.day, r.next_on, a.currency, a.archived_at IS NOT NULL AS "is_archived!"
               FROM barras.repetitions r
               JOIN barras.accounts a ON a.id = r.account_id
               WHERE r.user_id = $1
               ORDER BY r.created_at, r.id"#,
            user.as_uuid(),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        read.into_iter()
            .map(|read| {
                let row = RepetitionRow {
                    id: read.id,
                    account_id: read.account_id,
                    kind: read.kind,
                    amount: read.amount,
                    category_code: read.category_code,
                    category_id: read.category_id,
                    note: read.note,
                    day: read.day,
                    next_on: read.next_on,
                };
                row.repetition(currency(&read.currency)?, read.is_archived)
            })
            .collect()
    }

    async fn change(
        &self,
        user: UserId,
        id: RepetitionId,
        details: RepetitionDetails,
        at: OffsetDateTime,
    ) -> Result<Repetition, CapitalError> {
        let mut step = holding_person(&self.pool, user).await?;
        let row = locked_repetition(&mut step, user, id)
            .await?
            .ok_or(CapitalError::RepetitionNotFound)?;
        // Read once the row is locked, since a change that this one waited for may have given it
        // another account. That account is not locked: an archive of it a moment later is one after
        // the change.
        let had = sqlx::query!(
            r#"SELECT currency, archived_at IS NOT NULL AS "is_archived!"
               FROM barras.accounts
               WHERE id = $1 AND user_id = $2"#,
            row.account_id,
            user.as_uuid(),
        )
        .fetch_one(&mut *step)
        .await
        .map_err(database)?;
        let before = row.repetition(currency(&had.currency)?, had.is_archived)?;
        let account = locked_account(&mut step, user, details.account).await?;
        // One it had stays, archived since or not.
        if details.category != before.details.category
            && let CategoryChoice::Own { id, kind } = details.category
        {
            hold_category(&mut step, user, id, kind).await?;
        }
        let today = clock_of(&mut step, user, at).await?.local.date();
        let after = before.changed(details, account.currency, today)?;
        let row = RepetitionRow::of(&after);
        sqlx::query!(
            "UPDATE barras.repetitions \
             SET account_id = $3, amount = $4, category_code = $5, category_id = $6, note = $7, \
                 day = $8, next_on = $9, updated_at = $10 \
             WHERE id = $1 AND user_id = $2",
            row.id,
            user.as_uuid(),
            row.account_id,
            row.amount,
            row.category_code,
            row.category_id,
            row.note,
            row.day,
            row.next_on,
            at,
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        step.commit().await.map_err(database)?;
        Ok(after)
    }

    async fn stop(&self, user: UserId, id: RepetitionId) -> Result<(), CapitalError> {
        let mut step = holding_person(&self.pool, user).await?;
        let stopped = sqlx::query!(
            "DELETE FROM barras.repetitions WHERE id = $1 AND user_id = $2",
            id.as_uuid(),
            user.as_uuid(),
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        if stopped.rows_affected() == 0 {
            return Err(CapitalError::RepetitionNotFound);
        }
        step.commit().await.map_err(database)
    }

    async fn due(
        &self,
        at: OffsetDateTime,
        after: Option<RepetitionId>,
    ) -> Result<Vec<DueRepetition>, CapitalError> {
        // The rule of `Repetition::is_due`, and before it a bound that names no zone, which the index
        // on `next_on` can serve: no zone is a whole day ahead of UTC. The zone is `clock_of`'s.
        let rows = sqlx::query!(
            r#"SELECT r.id, r.user_id
               FROM barras.repetitions r
               JOIN barras.accounts a ON a.id = r.account_id
               LEFT JOIN barras.user_settings s ON s.user_id = r.user_id
               WHERE a.archived_at IS NULL
                 AND r.next_on <= (($1::timestamptz AT TIME ZONE 'UTC') + interval '1 day')::date
                 AND r.next_on + interval '1 hour'
                     <= $1::timestamptz AT TIME ZONE
                        CASE WHEN pg_input_is_valid('2000-01-01 00:00 ' || s.time_zone, 'timestamptz')
                             THEN s.time_zone ELSE $2::text END
                 AND r.id > COALESCE($3, '00000000-0000-0000-0000-000000000000'::uuid)
               ORDER BY r.id
               LIMIT $4"#,
            at,
            TimeZone::DEFAULT.as_str(),
            after.map(|after| after.as_uuid()),
            DUE_AT_ONCE,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        let due = rows.into_iter().map(|row| DueRepetition {
            user: UserId::from_uuid(row.user_id),
            id: RepetitionId::from_uuid(row.id),
        });
        Ok(due.collect())
    }

    async fn record_next(
        &self,
        due: DueRepetition,
        transaction: TransactionId,
        at: OffsetDateTime,
    ) -> Result<RepetitionStep, CapitalError> {
        let DueRepetition { user, id } = due;
        let mut step = self.pool.begin().await.map_err(database)?;
        // A long purge of one person must not hold back the run, which is everyone's.
        if !hold_person_unless_purged(&mut step, user)
            .await
            .map_err(database)?
        {
            return Ok(RepetitionStep::NotDue);
        }
        let Some(row) = locked_repetition(&mut step, user, id).await? else {
            return Ok(RepetitionStep::NotDue);
        };
        let account = AccountId::from_uuid(row.account_id);
        let (account, is_archived) = locked_account_or_archived(&mut step, user, account).await?;
        let repetition = row.repetition(account.currency, is_archived)?;
        let clock = clock_of(&mut step, user, at).await?;
        if !repetition.is_due(clock.local) {
            return Ok(RepetitionStep::NotDue);
        }
        let day_start = start_of(&mut step, &clock.zone, repetition.next_on).await?;
        let details = repetition.occurrence(day_start);
        // Whatever refuses it drops the step, and the repetition stays due.
        record_repeated(&mut step, user, transaction, &details, at).await?;
        sqlx::query!(
            "UPDATE barras.repetitions SET next_on = $3, updated_at = $4 \
             WHERE id = $1 AND user_id = $2",
            id.as_uuid(),
            user.as_uuid(),
            repetition.following(),
            at,
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        step.commit().await.map_err(database)?;
        Ok(RepetitionStep::Recorded)
    }
}

/// Starts the repetition `id` with `first`, which the step has just recorded by hand, unless the
/// person has the most allowed: whatever refuses it drops the step, and the transaction with it.
pub(super) async fn start_repetition(
    connection: &mut PgConnection,
    user: UserId,
    id: RepetitionId,
    first: &Transaction,
    at: OffsetDateTime,
) -> Result<(), CapitalError> {
    let details = &first.details;
    let occurred_on = clock_of(connection, user, details.occurred_at).await?;
    let today = clock_of(connection, user, at).await?;
    let [occurred_on, today] = [occurred_on, today].map(|clock| clock.local.date());
    let started = Repetition::started(id, details, first.currency, occurred_on, today);
    // Two started at once would each count them before the other's insert, and both pass at 49.
    lock_person(connection, Namespace::Repetitions, user)
        .await
        .map_err(database)?;
    let kept = sqlx::query_scalar!(
        r#"SELECT count(*) AS "kept!" FROM barras.repetitions WHERE user_id = $1"#,
        user.as_uuid(),
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    limits::may_add_repetition(usize::try_from(kept).map_err(|_| unreadable())?)?;
    let row = RepetitionRow::of(&started);
    sqlx::query!(
        "INSERT INTO barras.repetitions \
             (id, user_id, account_id, kind, amount, category_code, category_id, note, day, \
              next_on, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11)",
        row.id,
        user.as_uuid(),
        row.account_id,
        row.kind,
        row.amount,
        row.category_code,
        row.category_id,
        row.note,
        row.day,
        row.next_on,
        at,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(())
}

/// The person's repetition `id`, its row locked until the step ends. It joins no account: a row
/// that another change moved while this one waited would no longer meet the join, and read as none.
async fn locked_repetition(
    connection: &mut PgConnection,
    user: UserId,
    id: RepetitionId,
) -> Result<Option<RepetitionRow>, CapitalError> {
    sqlx::query_as!(
        RepetitionRow,
        "SELECT id, account_id, kind, amount, category_code, category_id, note, day, next_on \
         FROM barras.repetitions \
         WHERE id = $1 AND user_id = $2 \
         FOR UPDATE",
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)
}

/// What a person's clock says at an instant.
struct PersonClock {
    /// A zone Postgres knows, so not `TimeZone`, whose shape says less.
    zone: String,
    local: PrimitiveDateTime,
}

/// The clock of the person at `instant`, in the zone of their settings, or the default one of a
/// person who has none or whose zone Postgres does not know. Settings saves only a name it knows,
/// but a later release of the zones may drop that one, and `AT TIME ZONE` would then fail the job's
/// whole page for one person. `pg_input_is_valid` loads that one zone alone, where
/// `pg_timezone_names` reads every file, some 20 ms for each month recorded.
/// It also takes a few words of a date that are no zone, as `Monday`, which settings never saves.
async fn clock_of(
    connection: &mut PgConnection,
    user: UserId,
    instant: OffsetDateTime,
) -> Result<PersonClock, CapitalError> {
    sqlx::query_as!(
        PersonClock,
        r#"SELECT z.name AS "zone!", $2::timestamptz AT TIME ZONE z.name AS "local!"
           FROM (SELECT $1::uuid AS user_id) p
           LEFT JOIN barras.user_settings s ON s.user_id = p.user_id
           CROSS JOIN LATERAL (
               SELECT CASE WHEN pg_input_is_valid('2000-01-01 00:00 ' || s.time_zone, 'timestamptz')
                           THEN s.time_zone ELSE $3::text END AS name
           ) z"#,
        user.as_uuid(),
        instant,
        TimeZone::DEFAULT.as_str(),
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)
}

/// When `day` starts in the zone, by the rule that starts a month (`CashFlowStore`, the list of the
/// transactions), so that one of the 1st is never in the month before. Where the clocks skip
/// midnight it is the instant they go on from; where they pass it twice, as in Havana, it is the one
/// of the two that Postgres takes.
async fn start_of(
    connection: &mut PgConnection,
    zone: &str,
    day: Date,
) -> Result<OffsetDateTime, CapitalError> {
    sqlx::query_scalar!(
        r#"SELECT ($1::date)::timestamp AT TIME ZONE $2::text AS "start!""#,
        day,
        zone,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)
}

fn currency(stored: &str) -> Result<Currency, CapitalError> {
    let table = "accounts";
    Ok(Currency::new(stored).map_err(|_| StoreError::Unreadable { table })?)
}

fn unreadable() -> StoreError {
    StoreError::Unreadable { table: TABLE }
}

/// A row of `barras.repetitions`, without its person, whom every statement names, and the times it
/// was written at, which no answer holds.
struct RepetitionRow {
    id: Uuid,
    account_id: Uuid,
    kind: String,
    amount: Decimal,
    category_code: Option<String>,
    category_id: Option<Uuid>,
    note: Option<String>,
    day: i16,
    next_on: Date,
}

impl RepetitionRow {
    fn of(repetition: &Repetition) -> Self {
        let details = &repetition.details;
        let (category_code, category_id) = match details.category {
            CategoryChoice::Default(category) => (Some(category.code().to_owned()), None),
            CategoryChoice::Own { id, .. } => (None, Some(id.as_uuid())),
        };
        Self {
            id: repetition.id.as_uuid(),
            account_id: details.account.as_uuid(),
            kind: details.category.kind().code().to_owned(),
            amount: details.amount.amount(),
            category_code,
            category_id,
            note: details.note.as_ref().map(|note| note.as_str().to_owned()),
            day: i16::from(details.day.get()),
            next_on: repetition.next_on,
        }
    }

    /// The repetition, given what its account says.
    fn repetition(self, currency: Currency, is_archived: bool) -> Result<Repetition, CapitalError> {
        let category = category(&self.kind, self.category_code.as_deref(), self.category_id)
            .map_err(|_| unreadable())?;
        let note = self.note.as_deref().map(Note::parse).transpose();
        let day = u8::try_from(self.day).map_err(|_| unreadable())?;
        Ok(Repetition {
            id: RepetitionId::from_uuid(self.id),
            details: RepetitionDetails {
                account: AccountId::from_uuid(self.account_id),
                amount: Amount::new(self.amount).map_err(|_| unreadable())?,
                category,
                note: note.map_err(|_| unreadable())?,
                day: RepetitionDay::new(day).map_err(|_| unreadable())?,
            },
            currency,
            next_on: self.next_on,
            state: if is_archived {
                RepetitionState::AccountArchived
            } else {
                RepetitionState::Active
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_capital::domain::category::CategoryId;
    use barras_capital::domain::category_choice::DefaultCategory;
    use barras_capital::domain::transaction_kind::TransactionKind::{self, Expense, Income};
    use barras_kernel::AppError;
    use time::macros::date;

    use super::*;

    fn default(kind: TransactionKind, code: &str) -> CategoryChoice {
        CategoryChoice::Default(DefaultCategory::read(kind, code).unwrap())
    }

    fn repetition(category: CategoryChoice, note: Option<&str>) -> Repetition {
        Repetition {
            id: RepetitionId::generate(),
            details: RepetitionDetails {
                account: AccountId::generate(),
                amount: Amount::new(Decimal::new(1_250, 2)).unwrap(),
                category,
                note: note.map(|note| Note::parse(note).unwrap()),
                day: RepetitionDay::new(31).unwrap(),
            },
            currency: Currency::USD,
            next_on: date!(2027 - 02 - 28),
            state: RepetitionState::Active,
        }
    }

    #[test]
    fn a_repetition_of_each_kind_and_category_round_trips_through_its_row() {
        let own = CategoryChoice::Own {
            id: CategoryId::generate(),
            kind: Expense,
        };
        for repetition in [
            repetition(default(Income, "salary"), None),
            repetition(default(Expense, "housing"), Some("Arriendo")),
            repetition(own, None),
        ] {
            let read = RepetitionRow::of(&repetition).repetition(Currency::USD, false);
            assert_eq!(read.unwrap(), repetition);
        }
    }

    #[test]
    fn one_whose_account_is_archived_says_so() {
        let row = RepetitionRow::of(&repetition(default(Income, "salary"), None));
        let read = row.repetition(Currency::USD, true).unwrap();
        assert_eq!(read.state, RepetitionState::AccountArchived);
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut RepetitionRow); 7] = [
            |row| row.kind = "transfer".to_owned(),
            |row| row.amount = Decimal::ZERO,
            |row| row.category_code = Some("salary".to_owned()),
            |row| row.category_code = None,
            |row| row.note = Some("ñ".repeat(201)),
            |row| row.day = 32,
            |row| row.day = -1,
        ];
        for breaks in broken {
            let mut row = RepetitionRow::of(&repetition(default(Expense, "other"), None));
            breaks(&mut row);
            let error = row.repetition(Currency::USD, false).unwrap_err();
            assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            let sentence = "a row of barras.repetitions cannot be read";
            assert_eq!(cause.as_deref(), Some(sentence));
        }
        assert!(currency("pesos").is_err());
    }
}
