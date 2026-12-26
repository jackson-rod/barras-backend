//! What was read and waits for its person, in `barras.transaction_drafts` (BAR-43 spec §3.9; BAR-49
//! plan R2 to R7). Every statement of a person's names their id beside the draft's, and every time
//! it writes is the one the use case's clock gave.
//!
//! Each write is one transaction of the database, which holds the person first, as the purge does,
//! and locks the draft before any account. A deletion of a transaction locks them the other way
//! round, the accounts and then the draft its key turns null; no two wait for each other all the
//! same, since that draft is confirmed, and no step here locks an account with such a draft in
//! hand.

use async_trait::async_trait;
use barras_capital::domain::account::AccountId;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::category_choice::CategoryChoice;
use barras_capital::domain::claim::{Attempt, Made};
use barras_capital::domain::draft::{
    self, DUPLICATE_AMONG, DUPLICATE_WITHIN_DAYS, Draft, DraftId, DraftKey, DraftState,
    EarlierReading, NewReading, Proposal, ReadKind, ReadParts, ReadingStep,
};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::limits;
use barras_capital::domain::merchant::Merchant;
use barras_capital::domain::transaction::{TransactionDetails, TransactionId};
use barras_capital::ports::{DraftStore, TransactionRecorded};
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{Currency, Page, PageLimit, UserId};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::transaction_repository::{
    TransactionRow, as_it_is, category, hold_category, record_first,
};
use super::{StoreError, database, holding_person};
use crate::Pools;
use crate::claims::{Claimed, claiming};
use crate::person_lock::{Namespace, lock_person};

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "transaction_drafts";

/// How many drafts one step expires, so that none holds many people's rows for long.
const EXPIRED_AT_ONCE: i64 = 1_000;

/// The drafts of everyone, on the primary pool.
#[derive(Debug, Clone)]
pub struct CapitalDraftRepository {
    pool: PgPool,
}

impl CapitalDraftRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl DraftStore for CapitalDraftRepository {
    async fn keep(
        &self,
        user: UserId,
        reading: NewReading,
        at: OffsetDateTime,
    ) -> Result<Made<Draft>, CapitalError> {
        let mut step = holding_person(&self.pool, user).await?;
        // Two readings of one source at once would both find none, and two of any would both count
        // the same drafts.
        lock_person(&mut step, Namespace::Drafts, user)
            .await
            .map_err(database)?;
        let earlier = earlier_reading(&mut step, user, &reading).await?;
        let decided = draft::decide(earlier.as_ref().map(|(_, earlier)| *earlier))?;
        let id = earlier.map_or(reading.id, |(id, _)| id);
        if decided == ReadingStep::Answer {
            return Ok(Made::Repeat(open_draft(&mut *step, user, id).await?));
        }
        if decided == ReadingStep::Make {
            check_limit(&mut step, user).await?;
        }
        check_named(&mut step, user, &reading).await?;
        store(&mut step, user, id, &reading, at).await?;
        let draft = open_draft(&mut *step, user, id).await?;
        step.commit().await.map_err(database)?;
        Ok(Made::First(draft))
    }

    async fn list(
        &self,
        user: UserId,
        limit: PageLimit,
        after: Option<DraftKey>,
    ) -> Result<Page<Draft>, CapitalError> {
        draft::page_of(
            drafts(&self.pool, user, Sought::Ready { limit, after }).await?,
            limit,
        )
    }

    async fn find(&self, user: UserId, id: DraftId) -> Result<Draft, CapitalError> {
        open_draft(&self.pool, user, id).await
    }

    async fn confirm(
        &self,
        user: UserId,
        id: DraftId,
        attempt: Attempt<TransactionId, TransactionDetails>,
        at: OffsetDateTime,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        let transaction = attempt.id;
        let claimed = claiming(&self.pool, user, &[(transaction.as_uuid(), &attempt.sent)]).await?;
        let mut step = match claimed {
            Claimed::First(step) => step,
            // The draft is closed since, and is not looked at.
            Claimed::Repeat(mut step) => {
                let recorded = as_it_is(&mut step, user, transaction).await?;
                return Ok(Made::Repeat(recorded));
            }
        };
        let details = attempt.judged?;
        // Before the accounts. Whatever refuses the rest drops the step, and the draft stays open.
        hold_open(&mut step, user, id).await?;
        let recorded = record_first(&mut step, user, transaction, &details, at).await?;
        close(&mut step, user, id, Some(transaction), at).await?;
        step.commit().await.map_err(database)?;
        Ok(Made::First(recorded))
    }

    async fn discard(
        &self,
        user: UserId,
        id: DraftId,
        at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        let mut step = holding_person(&self.pool, user).await?;
        hold_open(&mut step, user, id).await?;
        close(&mut step, user, id, None, at).await?;
        step.commit().await.map_err(database)
    }

    async fn expire(
        &self,
        before: OffsetDateTime,
        at: OffsetDateTime,
    ) -> Result<u64, CapitalError> {
        // An array, which is read once: a plan may run a subquery of `IN` again for each row, and
        // its limit would start over. The role that runs it may read three columns alone, so it
        // answers a count and no row.
        let expired = sqlx::query!(
            "UPDATE barras.transaction_drafts \
             SET state = 'expired', closed_at = $2, account_id = NULL, kind = NULL, \
                 amount = NULL, currency = NULL, occurred_at = NULL, merchant = NULL, \
                 category_code = NULL, category_id = NULL \
             WHERE id = ANY(ARRAY( \
                 SELECT id FROM barras.transaction_drafts \
                 WHERE state = 'ready' AND created_at < $1 \
                 ORDER BY created_at \
                 LIMIT $3 \
                 FOR UPDATE SKIP LOCKED \
             ))",
            before,
            at,
            EXPIRED_AT_ONCE,
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(expired.rows_affected())
    }
}

/// The draft the source made before, its row locked until the step ends: one whose transaction is
/// being deleted waits for that to end.
async fn earlier_reading(
    connection: &mut PgConnection,
    user: UserId,
    reading: &NewReading,
) -> Result<Option<(DraftId, EarlierReading)>, CapitalError> {
    let row = sqlx::query!(
        r#"SELECT id, state, transaction_id IS NOT NULL AS "is_recorded!"
           FROM barras.transaction_drafts
           WHERE user_id = $1 AND fingerprint = $2
           FOR UPDATE"#,
        user.as_uuid(),
        reading.fingerprint.as_bytes().as_slice(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    row.map(|row| {
        let state = fixed_code::read::<DraftState>(&row.state).map_err(|_| unreadable())?;
        let earlier = EarlierReading {
            state,
            is_recorded: row.is_recorded,
        };
        Ok((DraftId::from_uuid(row.id), earlier))
    })
    .transpose()
}

/// Refuses a source never read before of a person who has the most drafts allowed.
async fn check_limit(connection: &mut PgConnection, user: UserId) -> Result<(), CapitalError> {
    let kept = sqlx::query!(
        r#"SELECT (SELECT count(*) FROM barras.transaction_drafts
                   WHERE user_id = $1 AND state = 'ready') AS "ready!",
                  (SELECT count(*) FROM barras.transaction_drafts
                   WHERE user_id = $1) AS "all!""#,
        user.as_uuid(),
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    let count = |count| usize::try_from(count).map_err(|_| unreadable());
    limits::may_draft(count(kept.ready)?, count(kept.all)?)
}

/// Refuses an account or an own category a draft may not name. The account is not locked: one
/// archived a moment later is one archived while the draft waits.
async fn check_named(
    connection: &mut PgConnection,
    user: UserId,
    reading: &NewReading,
) -> Result<(), CapitalError> {
    if let Some(account) = reading.account {
        sqlx::query_scalar!(
            "SELECT id FROM barras.accounts \
             WHERE id = $1 AND user_id = $2 AND archived_at IS NULL",
            account.as_uuid(),
            user.as_uuid(),
        )
        .fetch_optional(&mut *connection)
        .await
        .map_err(database)?
        .ok_or(CapitalError::AccountNotFound)?;
    }
    let kind = reading.parts.as_ref().and_then(|parts| parts.kind);
    if let Some(CategoryChoice::Own { id, kind }) = kind.and_then(ReadKind::category) {
        hold_category(connection, user, id, kind).await?;
    }
    Ok(())
}

/// Writes what was read as the draft `id`, over what is left of an earlier one.
async fn store(
    connection: &mut PgConnection,
    user: UserId,
    id: DraftId,
    reading: &NewReading,
    at: OffsetDateTime,
) -> Result<(), CapitalError> {
    let row = PartsRow::of(reading);
    let state = match reading.parts {
        Some(_) => DraftState::Ready,
        None => DraftState::Unreadable,
    };
    sqlx::query!(
        "INSERT INTO barras.transaction_drafts \
             (id, user_id, source, state, fingerprint, account_id, kind, amount, currency, \
              occurred_at, merchant, category_code, category_id, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) \
         ON CONFLICT (user_id, fingerprint) DO UPDATE \
         SET state = EXCLUDED.state, account_id = EXCLUDED.account_id, kind = EXCLUDED.kind, \
             amount = EXCLUDED.amount, currency = EXCLUDED.currency, \
             occurred_at = EXCLUDED.occurred_at, merchant = EXCLUDED.merchant, \
             category_code = EXCLUDED.category_code, category_id = EXCLUDED.category_id, \
             transaction_id = NULL, closed_at = NULL, created_at = EXCLUDED.created_at",
        id.as_uuid(),
        user.as_uuid(),
        reading.source.code(),
        state.code(),
        reading.fingerprint.as_bytes().as_slice(),
        row.account_id,
        row.kind,
        row.amount,
        row.currency,
        row.occurred_at,
        row.merchant,
        row.category_code,
        row.category_id,
        at,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(())
}

/// Locks the person's open draft `id` until the step ends; any other is `DRAFT_NOT_FOUND`.
async fn hold_open(
    connection: &mut PgConnection,
    user: UserId,
    id: DraftId,
) -> Result<(), CapitalError> {
    let held = sqlx::query_scalar!(
        "SELECT id FROM barras.transaction_drafts \
         WHERE id = $1 AND user_id = $2 AND state IN ('ready', 'unreadable') \
         FOR UPDATE",
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    held.map(|_| ()).ok_or(CapitalError::DraftNotFound)
}

/// Closes the draft held, as the transaction it became or as one discarded, and erases what it
/// holds.
async fn close(
    connection: &mut PgConnection,
    user: UserId,
    id: DraftId,
    became: Option<TransactionId>,
    at: OffsetDateTime,
) -> Result<(), CapitalError> {
    let state = match became {
        Some(_) => DraftState::Confirmed,
        None => DraftState::Discarded,
    };
    sqlx::query!(
        "UPDATE barras.transaction_drafts \
         SET state = $3, transaction_id = $4, closed_at = $5, account_id = NULL, kind = NULL, \
             amount = NULL, currency = NULL, occurred_at = NULL, merchant = NULL, \
             category_code = NULL, category_id = NULL \
         WHERE id = $1 AND user_id = $2",
        id.as_uuid(),
        user.as_uuid(),
        state.code(),
        became.map(|transaction| transaction.as_uuid()),
        at,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(())
}

/// Which of a person's drafts to read.
#[derive(Clone, Copy)]
enum Sought {
    /// The open one of that id.
    Open(DraftId),
    /// A page of the ready ones, and one more.
    Ready {
        limit: PageLimit,
        after: Option<DraftKey>,
    },
}

async fn open_draft(
    executor: impl PgExecutor<'_>,
    user: UserId,
    id: DraftId,
) -> Result<Draft, CapitalError> {
    let found = drafts(executor, user, Sought::Open(id)).await?;
    found.into_iter().next().ok_or(CapitalError::DraftNotFound)
}

/// Reads the drafts sought, newest first, each with the transaction that may be its duplicate, in
/// one statement: the page is cut first, by its own index, and each draft of it then looks at the
/// newest 1,000 of the person's transactions of the 6 days around its date. A draft that lacks its amount, its currency
/// or its date compares with none.
async fn drafts(
    executor: impl PgExecutor<'_>,
    user: UserId,
    sought: Sought,
) -> Result<Vec<Draft>, CapitalError> {
    let (id, limit, after) = match sought {
        Sought::Open(id) => (Some(id.as_uuid()), 1, None),
        Sought::Ready { limit, after } => (None, i64::from(limit.get()) + 1, after),
    };
    let read = sqlx::query!(
        r#"SELECT d.id, d.source, d.state, d.created_at, d.account_id, d.kind, d.amount,
                  d.currency, d.occurred_at, d.merchant, d.category_code, d.category_id,
                  t.id AS "like_id?", t.account_id AS "like_account_id?",
                  t.kind AS "like_kind?", t.amount AS "like_amount?",
                  t.category_code AS "like_category_code?", t.category_id AS "like_category_id?",
                  t.occurred_at AS "like_occurred_at?", t.note AS "like_note?",
                  t.repeated AS "like_repeated?"
           FROM barras.transaction_drafts d
           LEFT JOIN LATERAL (
               SELECT s.id, s.account_id, s.kind, s.amount, s.category_code, s.category_id,
                      s.occurred_at, s.note, s.repeated
               FROM (
                   SELECT n.id, n.account_id, n.kind, n.amount, n.category_code, n.category_id,
                          n.occurred_at, n.note, n.repeated
                   FROM barras.transactions n
                   WHERE n.user_id = $1
                     AND n.occurred_at >= d.occurred_at - make_interval(hours => $6)
                     AND n.occurred_at <= d.occurred_at + make_interval(hours => $6)
                   ORDER BY n.occurred_at DESC, n.id DESC
                   LIMIT $7
               ) s
               JOIN barras.accounts a ON a.id = s.account_id AND a.currency = d.currency
               WHERE s.amount = d.amount
                 AND (d.account_id IS NULL OR s.account_id = d.account_id)
               ORDER BY GREATEST(s.occurred_at - d.occurred_at, d.occurred_at - s.occurred_at),
                        s.id
               LIMIT 1
           ) t ON true
           WHERE d.user_id = $1
             AND d.state IN ('ready', 'unreadable')
             AND d.id = ANY(
                 CASE WHEN $2::uuid IS NOT NULL THEN ARRAY[$2::uuid]
                 ELSE ARRAY(
                     SELECT p.id FROM barras.transaction_drafts p
                     WHERE p.user_id = $1 AND p.state = 'ready'
                       AND (p.created_at, p.id)
                           < (COALESCE($3, 'infinity'::timestamptz),
                              COALESCE($4, 'ffffffff-ffff-ffff-ffff-ffffffffffff'::uuid))
                     ORDER BY p.created_at DESC, p.id DESC
                     LIMIT $5
                 ) END
             )
           ORDER BY d.created_at DESC, d.id DESC"#,
        user.as_uuid(),
        id,
        after.map(DraftKey::occurred_at),
        after.map(|after| after.id().as_uuid()),
        limit,
        24 * DUPLICATE_WITHIN_DAYS,
        i64::from(DUPLICATE_AMONG),
    )
    .fetch_all(executor)
    .await
    .map_err(database)?;
    read.into_iter()
        .map(|read| {
            let alike = match (
                read.like_id,
                read.like_account_id,
                read.like_kind,
                read.like_amount,
                read.like_occurred_at,
                read.like_repeated,
            ) {
                (
                    Some(id),
                    Some(account_id),
                    Some(kind),
                    Some(amount),
                    Some(occurred_at),
                    Some(repeated),
                ) => Some(TransactionRow {
                    id,
                    account_id,
                    kind,
                    amount,
                    category_code: read.like_category_code,
                    category_id: read.like_category_id,
                    occurred_at,
                    note: read.like_note,
                    repeated,
                }),
                _ => None,
            };
            let row = DraftRow {
                id: read.id,
                source: read.source,
                state: read.state,
                created_at: read.created_at,
                parts: PartsRow {
                    account_id: read.account_id,
                    kind: read.kind,
                    amount: read.amount,
                    currency: read.currency,
                    occurred_at: read.occurred_at,
                    merchant: read.merchant,
                    category_code: read.category_code,
                    category_id: read.category_id,
                },
            };
            row.draft(alike)
        })
        .collect()
}

fn unreadable() -> StoreError {
    StoreError::Unreadable { table: TABLE }
}

/// The columns of `barras.transaction_drafts` that hold what was read.
#[derive(Default)]
struct PartsRow {
    account_id: Option<Uuid>,
    kind: Option<String>,
    amount: Option<Decimal>,
    currency: Option<String>,
    occurred_at: Option<OffsetDateTime>,
    merchant: Option<String>,
    category_code: Option<String>,
    category_id: Option<Uuid>,
}

impl PartsRow {
    /// Nothing at all, the account included, when nothing was read.
    fn of(reading: &NewReading) -> Self {
        let Some(parts) = &reading.parts else {
            return Self::default();
        };
        let (category_code, category_id) = match parts.kind.and_then(ReadKind::category) {
            Some(CategoryChoice::Default(category)) => (Some(category.code().to_owned()), None),
            Some(CategoryChoice::Own { id, .. }) => (None, Some(id.as_uuid())),
            None => (None, None),
        };
        Self {
            account_id: reading.account.map(|id| id.as_uuid()),
            kind: parts.kind.map(|kind| kind.kind().code().to_owned()),
            amount: parts.amount.map(Amount::amount),
            currency: parts.currency.as_ref().map(|code| code.as_str().to_owned()),
            occurred_at: parts.occurred_at,
            merchant: parts.merchant.as_ref().map(|name| name.as_str().to_owned()),
            category_code,
            category_id,
        }
    }

    fn parts(self) -> Result<ReadParts, StoreError> {
        let kind = match self.kind {
            None => None,
            Some(kind) if self.category_code.is_none() && self.category_id.is_none() => {
                let kind = fixed_code::read(&kind).map_err(|_| unreadable())?;
                Some(ReadKind::Kind(kind))
            }
            Some(kind) => {
                let category = category(&kind, self.category_code.as_deref(), self.category_id);
                Some(ReadKind::Category(category.map_err(|_| unreadable())?))
            }
        };
        let amount = self.amount.map(Amount::new).transpose();
        let currency = self.currency.as_deref().map(Currency::new).transpose();
        let merchant = self.merchant.as_deref().map(Merchant::parse).transpose();
        Ok(ReadParts {
            kind,
            amount: amount.map_err(|_| unreadable())?,
            currency: currency.map_err(|_| unreadable())?,
            occurred_at: self.occurred_at,
            merchant: merchant.map_err(|_| unreadable())?,
        })
    }
}

/// An open row of `barras.transaction_drafts`, without its person, whom every statement names, and
/// its fingerprint, which no answer holds.
struct DraftRow {
    id: Uuid,
    source: String,
    state: String,
    created_at: OffsetDateTime,
    parts: PartsRow,
}

impl DraftRow {
    fn draft(self, alike: Option<TransactionRow>) -> Result<Draft, CapitalError> {
        let state = fixed_code::read::<DraftState>(&self.state).map_err(|_| unreadable())?;
        let account = self.parts.account_id.map(AccountId::from_uuid);
        let parts = self.parts.parts()?;
        let proposal = if state == DraftState::Ready {
            // The transaction is in the draft's currency, by which it was found.
            let possible_duplicate = match (alike, parts.currency) {
                (Some(row), Some(currency)) => Some(row.transaction(currency)?),
                _ => None,
            };
            Some(Proposal {
                account,
                parts,
                possible_duplicate,
            })
        } else {
            None
        };
        Ok(Draft {
            id: DraftId::from_uuid(self.id),
            source: fixed_code::read(&self.source).map_err(|_| unreadable())?,
            proposal,
            created_at: self.created_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_capital::domain::category::CategoryId;
    use barras_capital::domain::category_choice::DefaultCategory;
    use barras_capital::domain::draft::DraftSource;
    use barras_capital::domain::fingerprint::Fingerprint;
    use barras_capital::domain::transaction_kind::TransactionKind;
    use barras_kernel::AppError;

    use super::*;

    fn reading(kind: Option<ReadKind>) -> NewReading {
        NewReading {
            id: DraftId::generate(),
            source: DraftSource::Statement,
            fingerprint: Fingerprint::from_bytes([1; 32]),
            account: Some(AccountId::generate()),
            parts: Some(ReadParts {
                kind,
                amount: Some(Amount::new(Decimal::new(1_250, 2)).unwrap()),
                currency: Some(Currency::EUR),
                occurred_at: Some(OffsetDateTime::UNIX_EPOCH),
                merchant: Some(Merchant::parse("Tienda").unwrap()),
            }),
        }
    }

    fn ready(parts: PartsRow) -> DraftRow {
        DraftRow {
            id: DraftId::generate().as_uuid(),
            source: "statement".to_owned(),
            state: "ready".to_owned(),
            created_at: OffsetDateTime::UNIX_EPOCH,
            parts,
        }
    }

    #[test]
    fn what_was_read_round_trips_whatever_is_missing() {
        let kind = TransactionKind::Expense;
        let groceries = DefaultCategory::read(kind, "groceries").unwrap();
        let own = CategoryChoice::Own {
            id: CategoryId::generate(),
            kind,
        };
        let mut readings = vec![
            reading(None),
            reading(Some(ReadKind::Kind(kind))),
            reading(Some(ReadKind::Category(CategoryChoice::Default(groceries)))),
            reading(Some(ReadKind::Category(own))),
        ];
        let mut bare = reading(None);
        bare.account = None;
        bare.parts = Some(ReadParts::default());
        readings.push(bare);
        for reading in readings {
            let row = ready(PartsRow::of(&reading));
            let id = row.id;
            let draft = row.draft(None).unwrap();
            assert_eq!(draft.id.as_uuid(), id);
            assert_eq!(draft.source, reading.source);
            let proposal = draft.proposal.unwrap();
            assert_eq!(proposal.account, reading.account);
            assert_eq!(Some(proposal.parts), reading.parts);
        }
    }

    #[test]
    fn an_unreadable_source_keeps_nothing_not_even_the_account_picked() {
        let mut reading = reading(None);
        reading.parts = None;
        let row = DraftRow {
            state: "unreadable".to_owned(),
            ..ready(PartsRow::of(&reading))
        };
        assert_eq!(row.parts.account_id, None);
        assert_eq!(row.draft(None).unwrap().proposal, None);
    }

    #[test]
    fn a_row_no_draft_makes_is_unavailable_and_names_the_table_alone() {
        let good = || PartsRow::of(&reading(Some(ReadKind::Kind(TransactionKind::Expense))));
        let text = |text: &str| Some(text.to_owned());
        let parts = [
            PartsRow {
                kind: text("gift"),
                ..good()
            },
            PartsRow {
                category_code: text("salary"),
                ..good()
            },
            PartsRow {
                amount: Some(Decimal::ZERO),
                ..good()
            },
            PartsRow {
                currency: text("pesos"),
                ..good()
            },
            PartsRow {
                merchant: text(""),
                ..good()
            },
        ];
        let mut rows: Vec<DraftRow> = parts.into_iter().map(ready).collect();
        rows.push(DraftRow {
            source: "photo".to_owned(),
            ..ready(good())
        });
        rows.push(DraftRow {
            state: "open".to_owned(),
            ..ready(good())
        });
        for row in rows {
            let refused = row.draft(None).unwrap_err();
            assert_eq!(refused.code(), CapitalError::UNAVAILABLE);
            let cause = std::error::Error::source(&refused).map(ToString::to_string);
            let sentence = "a row of barras.transaction_drafts cannot be read";
            assert_eq!(cause.as_deref(), Some(sentence));
        }
    }
}
