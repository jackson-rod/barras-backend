//! A person's income and expenses, in `barras.transactions`, and what they make of the balances in
//! `barras.accounts` (BAR-43 spec §3.2, §3.3; BAR-44 plan R3, R4). Every statement names the
//! person's id beside the transaction's, and every time it writes is the one the use case's clock
//! gave.
//!
//! Each write is one transaction of the database. It holds the person first, as the purge does; then,
//! to record or to delete, the claim of the transaction's id (`claims`); then locks the row of the
//! transaction it changes, then the accounts by id, then the category, decides with the domain's
//! `ledger::decide` on what it then holds, and writes both. The accounts
//! to lock are read from the locked row, never before: another edit may have moved the transaction
//! while this one waited. A record that starts a repetition (`repetition_repository`) does so last.

use async_trait::async_trait;
use barras_capital::domain::account::{Account, AccountId};
use barras_capital::domain::amount::Amount;
use barras_capital::domain::category::CategoryId;
use barras_capital::domain::category_choice::{CategoryChoice, CategoryFilter, DefaultCategory};
use barras_capital::domain::claim::{Attempt, Made, RecordKind};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::ledger::{self, LedgerWrite, Posted};
use barras_capital::domain::limits;
use barras_capital::domain::note::Note;
use barras_capital::domain::transaction::{
    self, NewTransaction, Transaction, TransactionDetails, TransactionFilter, TransactionId,
    TransactionKey,
};
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_capital::ports::{TransactionRecorded, TransactionStore};
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{Currency, Page, PageLimit, UserId};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::account_repository::{locked_account_or_archived, locked_accounts, store_account};
use super::repetition_repository::start_repetition;
use super::{StoreError, database, holding_person};
use crate::Pools;
use crate::claims::{Claimed, claiming, deleted, deleted_uncleared, deleting};

/// The table the repository holds, as its unreadable rows name it.
pub(super) const TABLE: &str = "transactions";

/// The person's transactions, on the primary pool.
#[derive(Debug, Clone)]
pub struct CapitalTransactionRepository {
    pool: PgPool,
}

impl CapitalTransactionRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }

    /// Refuses a filter that names an account or a category that was never the person's: another
    /// person's answers as one that does not exist.
    async fn check_filter(
        &self,
        user: UserId,
        account: Option<Uuid>,
        category: Option<Uuid>,
    ) -> Result<(), CapitalError> {
        let known = sqlx::query!(
            r#"SELECT $2::uuid IS NULL OR EXISTS (
                          SELECT 1 FROM barras.accounts WHERE id = $2 AND user_id = $1
                      ) AS "account!",
                      $3::uuid IS NULL OR EXISTS (
                          SELECT 1 FROM barras.categories WHERE id = $3 AND user_id = $1
                      ) AS "category!""#,
            user.as_uuid(),
            account,
            category,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)?;
        if !known.account {
            Err(CapitalError::AccountNotFound)
        } else if !known.category {
            Err(CapitalError::CategoryNotFound)
        } else {
            Ok(())
        }
    }
}

#[async_trait]
impl TransactionStore for CapitalTransactionRepository {
    async fn record(
        &self,
        user: UserId,
        attempt: Attempt<TransactionId, NewTransaction>,
        at: OffsetDateTime,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        let id = attempt.id;
        let mut step = match claiming(&self.pool, user, &[(id.as_uuid(), &attempt.sent)]).await? {
            Claimed::First(step) => step,
            Claimed::Repeat(mut step) => {
                return as_it_is(&mut step, user, id).await.map(Made::Repeat);
            }
        };
        let new = attempt.judged?;
        let recorded = record_first(&mut step, user, id, &new.details, at).await?;
        if let Some(repetition) = new.repetition {
            start_repetition(&mut step, user, repetition, &recorded.transaction, at).await?;
        }
        step.commit().await.map_err(database)?;
        Ok(Made::First(recorded))
    }

    async fn edit(
        &self,
        user: UserId,
        id: TransactionId,
        details: TransactionDetails,
        at: OffsetDateTime,
    ) -> Result<TransactionRecorded, CapitalError> {
        let mut step = holding_person(&self.pool, user).await?;
        let before = locked_transaction(&mut step, user, id).await?;
        let is_repeated = before.repeated;
        let before = before.details()?;
        let write = LedgerWrite::Edit {
            before: &before,
            after: &details,
        };
        // One it had stays, archived since or not.
        let taken = Some(details.category).filter(|category| *category != before.category);
        let accounts = post(&mut step, user, write, taken, at).await?;
        let row = TransactionRow::of(id, &details, is_repeated);
        let stored = sqlx::query_as!(
            TransactionRow,
            "UPDATE barras.transactions \
             SET account_id = $3, kind = $4, amount = $5, category_code = $6, category_id = $7, \
                 occurred_at = $8, note = $9, updated_at = $10 \
             WHERE id = $1 AND user_id = $2 \
             RETURNING id, account_id, kind, amount, category_code, category_id, occurred_at, note, \
                       repeated",
            row.id,
            user.as_uuid(),
            row.account_id,
            row.kind,
            row.amount,
            row.category_code,
            row.category_id,
            row.occurred_at,
            row.note,
            at,
        )
        .fetch_one(&mut *step)
        .await
        .map_err(database)?;
        step.commit().await.map_err(database)?;
        recorded(stored, accounts)
    }

    async fn delete(
        &self,
        user: UserId,
        id: TransactionId,
        at: OffsetDateTime,
    ) -> Result<Account, CapitalError> {
        let kind = RecordKind::Transaction;
        let mut step = deleting(&self.pool, user, kind, &[id.as_uuid()], at).await?;
        let before = locked_transaction(&mut step, user, id).await?.details()?;
        let accounts = post(&mut step, user, LedgerWrite::Delete(&before), None, at).await?;
        sqlx::query!(
            "DELETE FROM barras.transactions WHERE id = $1 AND user_id = $2",
            id.as_uuid(),
            user.as_uuid(),
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        step.commit().await.map_err(database)?;
        Ok(accounts.account)
    }

    async fn list(
        &self,
        user: UserId,
        filter: TransactionFilter,
        limit: PageLimit,
        after: Option<TransactionKey>,
    ) -> Result<Page<Transaction>, CapitalError> {
        let (category_code, category_id) = match filter.category {
            Some(CategoryFilter::Code(code)) => (Some(code), None),
            Some(CategoryFilter::Own(id)) => (None, Some(id.as_uuid())),
            None => (None, None),
        };
        let account = filter.account.map(|id| id.as_uuid());
        let month = filter.month.as_ref();
        // The month's two ends become instants before anything is compared, and an end or a cursor
        // left out is one past every date, rather than behind an `IS NULL OR`: both keep the
        // comparison in the index in a plan made for any parameters.
        let read = sqlx::query!(
            r#"SELECT t.id, t.account_id, t.kind, t.amount, t.category_code, t.category_id,
                      t.occurred_at, t.note, t.repeated, a.currency
               FROM barras.transactions t
               JOIN barras.accounts a ON a.id = t.account_id
               WHERE t.user_id = $1
                 AND t.occurred_at
                     >= COALESCE(($2::date)::timestamp AT TIME ZONE $3::text, '-infinity')
                 AND t.occurred_at
                     < COALESCE(($2::date + interval '1 month') AT TIME ZONE $3::text, 'infinity')
                 AND (t.occurred_at, t.id)
                     < (COALESCE($4, 'infinity'::timestamptz),
                        COALESCE($5, 'ffffffff-ffff-ffff-ffff-ffffffffffff'::uuid))
                 AND ($6::text IS NULL OR t.kind = $6)
                 AND ($7::text IS NULL OR t.category_code = $7)
                 AND ($8::uuid IS NULL OR t.category_id = $8)
                 AND ($9::uuid IS NULL OR t.account_id = $9)
               ORDER BY t.occurred_at DESC, t.id DESC
               LIMIT $10"#,
            user.as_uuid(),
            month.map(|month| month.month.first_day()),
            month.map(|month| month.zone.as_str()),
            after.map(TransactionKey::occurred_at),
            after.map(|after| after.id().as_uuid()),
            filter.kind.map(FixedCode::code),
            category_code,
            category_id,
            account,
            i64::from(limit.get()) + 1,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        // A transaction read proves its account and its category the person's.
        if read.is_empty() {
            self.check_filter(user, account, category_id).await?;
        }
        let transactions = read
            .into_iter()
            .map(|read| {
                let row = TransactionRow {
                    id: read.id,
                    account_id: read.account_id,
                    kind: read.kind,
                    amount: read.amount,
                    category_code: read.category_code,
                    category_id: read.category_id,
                    occurred_at: read.occurred_at,
                    note: read.note,
                    repeated: read.repeated,
                };
                let currency = Currency::new(&read.currency)
                    .map_err(|_| StoreError::Unreadable { table: "accounts" })?;
                row.transaction(currency)
            })
            .collect::<Result<_, CapitalError>>()?;
        transaction::page_of(transactions, limit)
    }
}

/// Records a transaction whose id the step has claimed, for the first time. Whatever refuses it
/// answers before the step commits, which drops all of it.
pub(super) async fn record_first(
    connection: &mut PgConnection,
    user: UserId,
    id: TransactionId,
    details: &TransactionDetails,
    at: OffsetDateTime,
) -> Result<TransactionRecorded, CapitalError> {
    let deleted = deleted(&mut *connection, user, at).await?;
    check_limit(&mut *connection, user, deleted).await?;
    add(connection, user, id, details, Recording::ByHand, at).await
}

/// Records one month of a repetition whose row and account the step has locked, under the limit and
/// the balance rules of `record_first`, with no claim. The category may be archived since, and its
/// row is held by the transaction's own key to it. `barras-ingest` runs this, and its role may add
/// a transaction but neither read one's amount or note nor lock a category or delete a claim, so no
/// statement here does (BAR-115 plan R9, R10).
pub(super) async fn record_repeated(
    connection: &mut PgConnection,
    user: UserId,
    id: TransactionId,
    details: &TransactionDetails,
    at: OffsetDateTime,
) -> Result<(), CapitalError> {
    let deleted = deleted_uncleared(&mut *connection, user, at).await?;
    check_limit(&mut *connection, user, deleted).await?;
    add(connection, user, id, details, Recording::Repeated, at).await?;
    Ok(())
}

/// How a transaction comes to be recorded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Recording {
    /// By its person, who takes its category anew.
    ByHand,
    /// As a month of a repetition, which has its category already.
    Repeated,
}

/// Moves the balance and stores the row.
async fn add(
    connection: &mut PgConnection,
    user: UserId,
    id: TransactionId,
    details: &TransactionDetails,
    recording: Recording,
    at: OffsetDateTime,
) -> Result<TransactionRecorded, CapitalError> {
    let is_repeated = recording == Recording::Repeated;
    let taken = (!is_repeated).then_some(details.category);
    let write = LedgerWrite::Record(details);
    let accounts = post(&mut *connection, user, write, taken, at).await?;
    let row = TransactionRow::of(id, details, is_repeated);
    // It answers the id alone, for the role of `record_repeated`. What the details say is what the
    // row says: an amount has two places already and a date is cut to the microsecond.
    let stored = sqlx::query_scalar!(
        "INSERT INTO barras.transactions \
             (id, user_id, account_id, kind, amount, category_code, category_id, occurred_at, \
              note, repeated, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11) \
         ON CONFLICT (id) DO NOTHING \
         RETURNING id",
        row.id,
        user.as_uuid(),
        row.account_id,
        row.kind,
        row.amount,
        row.category_code,
        row.category_id,
        row.occurred_at,
        row.note,
        row.repeated,
        at,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    // A transaction made with no claim, as those before `barras.record_claims`, holds its id.
    stored.ok_or(CapitalError::RecordIdTaken)?;
    Ok(TransactionRecorded {
        transaction: Transaction {
            id,
            details: details.clone(),
            currency: accounts.account.currency,
            is_repeated,
        },
        accounts,
    })
}

/// The person's transaction and its account as they are now, archived or not, for the repeat that
/// holds its claim. Both are locked, in the order of every write, so that no edit moves the
/// transaction between the reading of one and the other.
pub(super) async fn as_it_is(
    connection: &mut PgConnection,
    user: UserId,
    id: TransactionId,
) -> Result<TransactionRecorded, CapitalError> {
    let row = locked_transaction(connection, user, id).await?;
    let account = AccountId::from_uuid(row.account_id);
    let (account, _) = locked_account_or_archived(connection, user, account).await?;
    Ok(TransactionRecorded {
        transaction: row.transaction(account.currency)?,
        accounts: Posted {
            account,
            left: None,
        },
    })
}

/// Refuses a person who keeps the most transactions allowed. No lock of the person's is taken, as
/// the counts of their accounts and categories do: records at once may each count before the
/// others' insert and leave a few over the limit, which does no harm, and a lock would make every
/// record of a person wait for the others. It reads an index alone, about 7 ms at the limit.
async fn check_limit(
    connection: &mut PgConnection,
    user: UserId,
    deleted: usize,
) -> Result<(), CapitalError> {
    let recorded = sqlx::query_scalar!(
        r#"SELECT count(*) AS "recorded!" FROM barras.transactions WHERE user_id = $1"#,
        user.as_uuid(),
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    let recorded =
        usize::try_from(recorded).map_err(|_| StoreError::Unreadable { table: TABLE })?;
    limits::may_record_transaction(recorded, deleted)
}

/// The person's transaction `id`, its row locked until the step ends, so that a write undoes what
/// is there; another person's or none answers `TRANSACTION_NOT_FOUND`. It joins no account: a row
/// that another edit moved while this one waited would no longer meet the join, and read as none.
async fn locked_transaction(
    connection: &mut PgConnection,
    user: UserId,
    id: TransactionId,
) -> Result<TransactionRow, CapitalError> {
    let row = sqlx::query_as!(
        TransactionRow,
        "SELECT id, account_id, kind, amount, category_code, category_id, occurred_at, note, \
                repeated \
         FROM barras.transactions \
         WHERE id = $1 AND user_id = $2 \
         FOR UPDATE",
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    row.ok_or(CapitalError::TransactionNotFound)
}

/// Locks the accounts `write` names, then `taken`, the category it takes anew; decides, and stores
/// the accounts.
async fn post(
    connection: &mut PgConnection,
    user: UserId,
    write: LedgerWrite<'_>,
    taken: Option<CategoryChoice>,
    at: OffsetDateTime,
) -> Result<Posted, CapitalError> {
    let locked = locked_accounts(connection, user, write.accounts().collect()).await?;
    if let Some(CategoryChoice::Own { id, kind }) = taken {
        hold_category(connection, user, id, kind).await?;
    }
    let decided = ledger::decide(write, &locked, at)?;
    let account = store_account(connection, user, decided.account).await?;
    let left = match decided.left {
        Some(left) => Some(store_account(connection, user, left).await?),
        None => None,
    };
    Ok(Posted { account, left })
}

/// Holds the person's active category of `kind` as it is until the step ends, so that an archive
/// waits for the transaction that takes it; any other answers `CATEGORY_NOT_FOUND`.
pub(super) async fn hold_category(
    connection: &mut PgConnection,
    user: UserId,
    id: CategoryId,
    kind: TransactionKind,
) -> Result<(), CapitalError> {
    let held = sqlx::query_scalar!(
        "SELECT id FROM barras.categories \
         WHERE id = $1 AND user_id = $2 AND kind = $3 AND archived_at IS NULL \
         FOR SHARE",
        id.as_uuid(),
        user.as_uuid(),
        kind.code(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    held.map(|_| ()).ok_or(CapitalError::CategoryNotFound)
}

/// The answer of a write: the row as stored, so that it is what the next list reads.
fn recorded(row: TransactionRow, accounts: Posted) -> Result<TransactionRecorded, CapitalError> {
    Ok(TransactionRecorded {
        transaction: row.transaction(accounts.account.currency)?,
        accounts,
    })
}

/// A row of `barras.transactions`, without its person, whom every statement names, and the times
/// it was written at, which no answer holds.
pub(super) struct TransactionRow {
    pub(super) id: Uuid,
    pub(super) account_id: Uuid,
    pub(super) kind: String,
    pub(super) amount: Decimal,
    pub(super) category_code: Option<String>,
    pub(super) category_id: Option<Uuid>,
    pub(super) occurred_at: OffsetDateTime,
    pub(super) note: Option<String>,
    pub(super) repeated: bool,
}

impl TransactionRow {
    fn of(id: TransactionId, details: &TransactionDetails, repeated: bool) -> Self {
        let (category_code, category_id) = match details.category {
            CategoryChoice::Default(category) => (Some(category.code().to_owned()), None),
            CategoryChoice::Own { id, .. } => (None, Some(id.as_uuid())),
        };
        Self {
            id: id.as_uuid(),
            account_id: details.account.as_uuid(),
            kind: details.kind().code().to_owned(),
            amount: details.amount.amount(),
            category_code,
            category_id,
            occurred_at: details.occurred_at,
            note: details.note.as_ref().map(|note| note.as_str().to_owned()),
            repeated,
        }
    }

    fn details(self) -> Result<TransactionDetails, CapitalError> {
        let unreadable = || StoreError::Unreadable { table: TABLE };
        let category = category(&self.kind, self.category_code.as_deref(), self.category_id)?;
        let note = self.note.as_deref().map(Note::parse).transpose();
        Ok(TransactionDetails {
            account: AccountId::from_uuid(self.account_id),
            amount: Amount::new(self.amount).map_err(|_| unreadable())?,
            category,
            occurred_at: self.occurred_at,
            note: note.map_err(|_| unreadable())?,
        })
    }

    pub(super) fn transaction(self, currency: Currency) -> Result<Transaction, CapitalError> {
        Ok(Transaction {
            id: TransactionId::from_uuid(self.id),
            currency,
            is_repeated: self.repeated,
            details: self.details()?,
        })
    }
}

/// The category a row names, by a code of its kind's catalog or by the id of one the person made.
pub(super) fn category(
    kind: &str,
    code: Option<&str>,
    id: Option<Uuid>,
) -> Result<CategoryChoice, StoreError> {
    let unreadable = || StoreError::Unreadable { table: TABLE };
    let kind = fixed_code::read::<TransactionKind>(kind).map_err(|_| unreadable())?;
    match (code, id) {
        (Some(code), None) => {
            let category = DefaultCategory::read(kind, code).map_err(|_| unreadable())?;
            Ok(CategoryChoice::Default(category))
        }
        (None, Some(id)) => Ok(CategoryChoice::Own {
            id: CategoryId::from_uuid(id),
            kind,
        }),
        _ => Err(unreadable()),
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn transaction(category: CategoryChoice, note: Option<&str>) -> Transaction {
        Transaction {
            id: TransactionId::generate(),
            details: TransactionDetails {
                account: AccountId::generate(),
                amount: Amount::new(Decimal::new(1_250, 2)).unwrap(),
                category,
                occurred_at: OffsetDateTime::UNIX_EPOCH,
                note: note.map(|note| Note::parse(note).unwrap()),
            },
            currency: Currency::USD,
            is_repeated: false,
        }
    }

    fn default(kind: TransactionKind, code: &str) -> CategoryChoice {
        CategoryChoice::Default(DefaultCategory::read(kind, code).unwrap())
    }

    #[test]
    fn a_transaction_of_each_kind_and_category_round_trips_through_its_row() {
        let own = CategoryId::generate();
        let kind = TransactionKind::Expense;
        for (transaction, codes, id) in [
            (
                transaction(default(TransactionKind::Income, "salary"), None),
                ("income", Some("salary")),
                None,
            ),
            (
                transaction(default(kind, "other"), Some("Mercado")),
                ("expense", Some("other")),
                None,
            ),
            (
                transaction(CategoryChoice::Own { id: own, kind }, None),
                ("expense", None),
                Some(own.as_uuid()),
            ),
        ] {
            let row = TransactionRow::of(transaction.id, &transaction.details, false);
            assert_eq!((row.kind.as_str(), row.category_code.as_deref()), codes);
            assert_eq!(row.category_id, id);
            assert_eq!(row.transaction(Currency::USD).unwrap(), transaction);
        }
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut TransactionRow); 6] = [
            |row| row.kind = "transfer".to_owned(),
            |row| row.amount = Decimal::ZERO,
            |row| row.category_code = Some("salary".to_owned()),
            |row| row.category_code = None,
            |row| row.category_id = Some(Uuid::nil()),
            |row| row.note = Some("ñ".repeat(201)),
        ];
        for breaks in broken {
            let stored = transaction(default(TransactionKind::Expense, "other"), None);
            let mut row = TransactionRow::of(stored.id, &stored.details, false);
            breaks(&mut row);
            let error = row.transaction(Currency::USD).unwrap_err();
            assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            assert_eq!(
                cause.as_deref(),
                Some("a row of barras.transactions cannot be read")
            );
        }
    }
}
