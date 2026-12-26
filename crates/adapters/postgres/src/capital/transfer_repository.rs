//! `TransferStore` over `barras.transfers` and the balances in `barras.accounts`. Each write is one
//! database transaction that locks in the order of a write of `barras.transactions`: the person,
//! then the claim of the transfer's id (`claims`), then the transfer, then its accounts by id (BAR-114 plan R2 to R4, R8).

use async_trait::async_trait;
use barras_capital::domain::account::AccountId;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::claim::{Attempt, Made, RecordKind};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::note::Note;
use barras_capital::domain::transfer::{
    self, MovedMoney, NewTransfer, Transfer, TransferAccounts, TransferId, TransferKey,
    TransferSides, Transferred,
};
use barras_capital::domain::{limits, record_key};
use barras_capital::ports::TransferStore;
use barras_kernel::{Currency, Page, PageLimit, UserId};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::account_repository::{locked_account_or_archived, locked_accounts, store_account};
use super::{StoreError, database};
use crate::Pools;
use crate::claims::{Claimed, claiming, deleted, deleting};

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "transfers";

/// The person's transfers, on the primary pool.
#[derive(Debug, Clone)]
pub struct CapitalTransferRepository {
    pool: PgPool,
}

impl CapitalTransferRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }

    /// Refuses an account that was never the person's: another person's answers as one that does
    /// not exist.
    async fn check_account(&self, user: UserId, account: AccountId) -> Result<(), CapitalError> {
        let known = sqlx::query_scalar!(
            r#"SELECT EXISTS (
                   SELECT 1 FROM barras.accounts WHERE id = $1 AND user_id = $2
               ) AS "known!""#,
            account.as_uuid(),
            user.as_uuid(),
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)?;
        if known {
            Ok(())
        } else {
            Err(CapitalError::AccountNotFound)
        }
    }
}

#[async_trait]
impl TransferStore for CapitalTransferRepository {
    async fn record(
        &self,
        user: UserId,
        attempt: Attempt<TransferId, NewTransfer>,
        at: OffsetDateTime,
    ) -> Result<Made<Transferred>, CapitalError> {
        let id = attempt.id;
        let mut step = match claiming(&self.pool, user, &[(id.as_uuid(), &attempt.sent)]).await? {
            Claimed::First(step) => step,
            Claimed::Repeat(mut step) => {
                return as_it_is(&mut step, user, id).await.map(Made::Repeat);
            }
        };
        let new = attempt.judged?;
        check_limit(&mut step, user, at).await?;
        let locked = locked_accounts(&mut step, user, new.accounts.ids().to_vec()).await?;
        // Whatever refuses the write returns early, and the dropped step has written nothing.
        let done = transfer::record(id, new, &locked, at)?;
        let sides = store_sides(&mut step, user, done.sides).await?;
        let row = TransferRow::of(done.transfer);
        let stored = sqlx::query_as!(
            TransferRow,
            r#"INSERT INTO barras.transfers
                   (id, user_id, from_account_id, to_account_id, sent, received, occurred_at, note,
                    created_at)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
               ON CONFLICT (id) DO NOTHING
               RETURNING id, from_account_id, to_account_id, sent, received, occurred_at, note,
                         $10::text AS "sent_currency!", $11::text AS "received_currency!""#,
            row.id,
            user.as_uuid(),
            row.from_account_id,
            row.to_account_id,
            row.sent,
            row.received,
            row.occurred_at,
            row.note,
            at,
            row.sent_currency,
            row.received_currency,
        )
        .fetch_optional(&mut *step)
        .await
        .map_err(database)?;
        // A transfer made with no claim, as those before `barras.record_claims`, holds its id.
        let stored = stored.ok_or(CapitalError::RecordIdTaken)?;
        step.commit().await.map_err(database)?;
        Ok(Made::First(Transferred {
            transfer: stored.try_into()?,
            sides,
        }))
    }

    async fn delete(
        &self,
        user: UserId,
        id: TransferId,
        at: OffsetDateTime,
    ) -> Result<TransferSides, CapitalError> {
        let kind = RecordKind::Transfer;
        let mut step = deleting(&self.pool, user, kind, &[id.as_uuid()], at).await?;
        let money = locked_transfer(&mut step, user, id).await?;
        let locked = locked_accounts(&mut step, user, money.accounts.ids().to_vec()).await?;
        let sides = transfer::undo(money, &locked, at)?;
        let sides = store_sides(&mut step, user, sides).await?;
        sqlx::query!(
            "DELETE FROM barras.transfers WHERE id = $1 AND user_id = $2",
            id.as_uuid(),
            user.as_uuid(),
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        step.commit().await.map_err(database)?;
        Ok(sides)
    }

    async fn list(
        &self,
        user: UserId,
        account: Option<AccountId>,
        limit: PageLimit,
        after: Option<TransferKey>,
    ) -> Result<Page<Transfer>, CapitalError> {
        let read = sqlx::query_as!(
            TransferRow,
            r#"SELECT t.id, t.from_account_id, t.to_account_id, t.sent, t.received, t.occurred_at,
                      t.note, source.currency AS sent_currency, target.currency AS received_currency
               FROM barras.transfers t
               JOIN barras.accounts source ON source.id = t.from_account_id
               JOIN barras.accounts target ON target.id = t.to_account_id
               WHERE t.user_id = $1
                 AND (t.occurred_at, t.id)
                     < (COALESCE($2, 'infinity'::timestamptz),
                        COALESCE($3, 'ffffffff-ffff-ffff-ffff-ffffffffffff'::uuid))
                 AND ($4::uuid IS NULL OR $4 IN (t.from_account_id, t.to_account_id))
               ORDER BY t.occurred_at DESC, t.id DESC
               LIMIT $5"#,
            user.as_uuid(),
            after.map(TransferKey::occurred_at),
            after.map(|after| after.id().as_uuid()),
            account.map(|account| account.as_uuid()),
            i64::from(limit.get()) + 1,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        // A transfer read proves its accounts the person's.
        if read.is_empty()
            && let Some(account) = account
        {
            self.check_account(user, account).await?;
        }
        let transfers = read
            .into_iter()
            .map(Transfer::try_from)
            .collect::<Result<_, _>>()?;
        record_key::page_of(transfers, limit, TransferKey::of)
    }
}

/// The person's transfer and both its accounts as they are now, archived or not, for the repeat that
/// holds its claim, which keeps the transfer from being deleted: no write changes one. The accounts
/// are locked, in the order of every write, so that both are read as one moment left them.
async fn as_it_is(
    connection: &mut PgConnection,
    user: UserId,
    id: TransferId,
) -> Result<Transferred, CapitalError> {
    let row = sqlx::query_as!(
        TransferRow,
        "SELECT t.id, t.from_account_id, t.to_account_id, t.sent, t.received, t.occurred_at, \
                t.note, source.currency AS sent_currency, target.currency AS received_currency \
         FROM barras.transfers t \
         JOIN barras.accounts source ON source.id = t.from_account_id \
         JOIN barras.accounts target ON target.id = t.to_account_id \
         WHERE t.id = $1 AND t.user_id = $2",
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    let transfer = Transfer::try_from(row.ok_or(CapitalError::TransferNotFound)?)?;
    let accounts = transfer.money.accounts;
    let [first, second] = {
        let mut ids = accounts.ids();
        ids.sort_unstable();
        ids
    };
    let (first, _) = locked_account_or_archived(connection, user, first).await?;
    let (second, _) = locked_account_or_archived(connection, user, second).await?;
    let sides = if first.id == accounts.from() {
        TransferSides {
            from: first,
            to: second,
        }
    } else {
        TransferSides {
            from: second,
            to: first,
        }
    };
    Ok(Transferred { transfer, sides })
}

/// Refuses a person who keeps the most transfers allowed, with no lock of theirs, for the reason
/// the count of the transactions gives.
async fn check_limit(
    connection: &mut PgConnection,
    user: UserId,
    at: OffsetDateTime,
) -> Result<(), CapitalError> {
    let recorded = sqlx::query_scalar!(
        r#"SELECT count(*) AS "recorded!" FROM barras.transfers WHERE user_id = $1"#,
        user.as_uuid(),
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    let recorded =
        usize::try_from(recorded).map_err(|_| StoreError::Unreadable { table: TABLE })?;
    limits::may_record_transfer(recorded, deleted(connection, user, at).await?)
}

/// What the person's transfer `id` moved, its row locked until the step ends, so that two
/// deletions undo it once; another person's or none answers `TRANSFER_NOT_FOUND`.
async fn locked_transfer(
    connection: &mut PgConnection,
    user: UserId,
    id: TransferId,
) -> Result<MovedMoney, CapitalError> {
    let row = sqlx::query!(
        "SELECT from_account_id, to_account_id, sent, received \
         FROM barras.transfers \
         WHERE id = $1 AND user_id = $2 \
         FOR UPDATE",
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    let row = row.ok_or(CapitalError::TransferNotFound)?;
    money(
        row.from_account_id,
        row.to_account_id,
        row.sent,
        row.received,
    )
}

/// Stores both accounts, locked already, and answers them as stored.
async fn store_sides(
    connection: &mut PgConnection,
    user: UserId,
    sides: TransferSides,
) -> Result<TransferSides, CapitalError> {
    Ok(TransferSides {
        from: store_account(connection, user, sides.from).await?,
        to: store_account(connection, user, sides.to).await?,
    })
}

/// What a row of `barras.transfers` says it moved.
pub(super) fn money(
    from: Uuid,
    to: Uuid,
    sent: Decimal,
    received: Decimal,
) -> Result<MovedMoney, CapitalError> {
    let unreadable = || StoreError::Unreadable { table: TABLE };
    let accounts = TransferAccounts::new(AccountId::from_uuid(from), AccountId::from_uuid(to));
    Ok(MovedMoney {
        accounts: accounts.map_err(|_| unreadable())?,
        sent: Amount::new(sent).map_err(|_| unreadable())?,
        received: Amount::new(received).map_err(|_| unreadable())?,
    })
}

/// A row of `barras.transfers` with the currencies of its accounts, without its person, whom every
/// statement names, and the time it was written at, which no answer holds.
struct TransferRow {
    id: Uuid,
    from_account_id: Uuid,
    to_account_id: Uuid,
    sent: Decimal,
    received: Decimal,
    sent_currency: String,
    received_currency: String,
    occurred_at: OffsetDateTime,
    note: Option<String>,
}

impl TransferRow {
    fn of(transfer: Transfer) -> Self {
        let money = transfer.money;
        Self {
            id: transfer.id.as_uuid(),
            from_account_id: money.accounts.from().as_uuid(),
            to_account_id: money.accounts.to().as_uuid(),
            sent: money.sent.amount(),
            received: money.received.amount(),
            sent_currency: transfer.sent_currency.as_str().to_owned(),
            received_currency: transfer.received_currency.as_str().to_owned(),
            occurred_at: transfer.occurred_at,
            note: transfer.note.map(|note| note.as_str().to_owned()),
        }
    }
}

impl TryFrom<TransferRow> for Transfer {
    type Error = CapitalError;

    fn try_from(row: TransferRow) -> Result<Self, CapitalError> {
        let currency = |code: &str| {
            Currency::new(code).map_err(|_| StoreError::Unreadable { table: "accounts" })
        };
        let note = row.note.as_deref().map(Note::parse).transpose();
        Ok(Self {
            id: TransferId::from_uuid(row.id),
            money: money(
                row.from_account_id,
                row.to_account_id,
                row.sent,
                row.received,
            )?,
            sent_currency: currency(&row.sent_currency)?,
            received_currency: currency(&row.received_currency)?,
            occurred_at: row.occurred_at,
            note: note.map_err(|_| StoreError::Unreadable { table: TABLE })?,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn transfer(note: Option<&str>) -> Transfer {
        let accounts = TransferAccounts::new(AccountId::generate(), AccountId::generate());
        Transfer {
            id: TransferId::generate(),
            money: MovedMoney {
                accounts: accounts.unwrap(),
                sent: Amount::new(Decimal::new(1_250, 2)).unwrap(),
                received: Amount::new(Decimal::new(5_000_000, 2)).unwrap(),
            },
            sent_currency: Currency::USD,
            received_currency: Currency::COP,
            occurred_at: OffsetDateTime::UNIX_EPOCH,
            note: note.map(|note| Note::parse(note).unwrap()),
        }
    }

    #[test]
    fn a_transfer_round_trips_through_its_row() {
        for transfer in [transfer(None), transfer(Some("Pago"))] {
            let row = TransferRow::of(transfer.clone());
            assert_eq!(
                (row.sent, row.received),
                (Decimal::new(1_250, 2), 50_000.into())
            );
            assert_eq!(row.sent_currency, "USD");
            assert_eq!(Transfer::try_from(row).unwrap(), transfer);
        }
    }

    #[test]
    fn a_row_no_transfer_could_have_written_is_unreadable() {
        let breaks: [fn(&mut TransferRow); 6] = [
            |row| row.to_account_id = row.from_account_id,
            |row| row.sent = Decimal::ZERO,
            |row| row.received = Decimal::ZERO,
            |row| row.note = Some(String::new()),
            |row| row.sent_currency = "pesos".to_owned(),
            |row| row.received_currency = "pesos".to_owned(),
        ];
        for change in breaks {
            let mut row = TransferRow::of(transfer(None));
            change(&mut row);
            let refused = Transfer::try_from(row).unwrap_err();
            assert_eq!(refused.code(), CapitalError::UNAVAILABLE);
        }
    }
}
