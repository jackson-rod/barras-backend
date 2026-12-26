//! A person's accounts, in `barras.accounts` (BAR-23 plan S3, S5). Every statement names the
//! person's id beside the account's, so that no person reaches another's account, an archived one
//! reads as none, and every time it writes is the one the use case's clock gave, bound to the
//! statement, never the database's `now()`. Each write is one transaction that reads what it
//! decides on, locked, and decides with the domain's functions, as the module's fake does.

use async_trait::async_trait;
use barras_capital::domain::account::{Account, AccountChange, AccountId, NewAccount};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::balance::Balance;
use barras_capital::domain::claim::{Attempt, Made};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::limits;
use barras_capital::domain::name::Name;
use barras_capital::domain::place::Kept;
use barras_capital::ports::AccountStore;
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{Currency, Institution, UserId};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{StoreError, database};
use crate::Pools;
use crate::claims::{Claimed, claiming};
use crate::person_lock::{Namespace, lock_person};

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "accounts";

/// The person's accounts, on the primary pool.
#[derive(Debug, Clone)]
pub struct CapitalAccountRepository {
    pool: PgPool,
}

impl CapitalAccountRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl AccountStore for CapitalAccountRepository {
    async fn list(&self, user: UserId) -> Result<Vec<Account>, CapitalError> {
        let rows = sqlx::query_as!(
            AccountRow,
            "SELECT id, name, kind, institution, currency, balance, opening_balance, created_at, \
                    updated_at \
             FROM barras.accounts \
             WHERE user_id = $1 AND archived_at IS NULL \
             ORDER BY created_at, id",
            user.as_uuid(),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter().map(Account::try_from).collect()
    }

    async fn among(
        &self,
        user: UserId,
        ids: &[AccountId],
    ) -> Result<Vec<Kept<Account>>, CapitalError> {
        let ids: Vec<Uuid> = ids.iter().map(AccountId::as_uuid).collect();
        let rows = sqlx::query!(
            "SELECT id, name, kind, institution, currency, balance, opening_balance, created_at, \
                    updated_at, \
                    archived_at IS NOT NULL AS \"is_archived!\" \
             FROM barras.accounts \
             WHERE user_id = $1 AND id = ANY($2)",
            user.as_uuid(),
            &ids,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        let kept = rows.into_iter().map(|row| {
            let stored = AccountRow {
                id: row.id,
                name: row.name,
                kind: row.kind,
                institution: row.institution,
                currency: row.currency,
                balance: row.balance,
                opening_balance: row.opening_balance,
                created_at: row.created_at,
                updated_at: row.updated_at,
            };
            Ok(Kept {
                record: stored.try_into()?,
                is_archived: row.is_archived,
            })
        });
        kept.collect()
    }

    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<AccountId, NewAccount>,
        at: OffsetDateTime,
    ) -> Result<Made<Account>, CapitalError> {
        let id = attempt.id;
        let mut step = match claiming(&self.pool, user, &[(id.as_uuid(), &attempt.sent)]).await? {
            Claimed::First(step) => step,
            Claimed::Repeat(mut step) => {
                let (account, _) = locked_account_or_archived(&mut step, user, id).await?;
                return Ok(Made::Repeat(account));
            }
        };
        let new = attempt.judged?;
        // Two creates of one person at once would each count the accounts before the other's
        // insert, and both pass at 49: under the person's lock the second waits, then counts 50.
        lock_person(&mut step, Namespace::Accounts, user)
            .await
            .map_err(database)?;
        let made = sqlx::query!(
            r#"SELECT count(*) FILTER (WHERE archived_at IS NULL) AS "active!",
                      count(*) AS "all!"
               FROM barras.accounts
               WHERE user_id = $1"#,
            user.as_uuid(),
        )
        .fetch_one(&mut *step)
        .await
        .map_err(database)?;
        let count =
            |rows: i64| usize::try_from(rows).map_err(|_| StoreError::Unreadable { table: TABLE });
        // A person at a limit is refused here, and the dropped step has written nothing.
        limits::may_add(count(made.active)?, count(made.all)?)?;
        let row = AccountRow::from(new.open(at));
        let stored = sqlx::query_as!(
            AccountRow,
            "INSERT INTO barras.accounts \
                 (id, user_id, name, kind, institution, currency, balance, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
             ON CONFLICT (id) DO NOTHING \
             RETURNING id, name, kind, institution, currency, balance, opening_balance, \
                       created_at, updated_at",
            row.id,
            user.as_uuid(),
            row.name,
            row.kind,
            row.institution,
            row.currency,
            row.balance,
            row.created_at,
            row.updated_at,
        )
        .fetch_optional(&mut *step)
        .await
        .map_err(database)?;
        // An account made with no claim, as those before `barras.record_claims`, holds its id.
        let stored = stored.ok_or(CapitalError::RecordIdTaken)?;
        step.commit().await.map_err(database)?;
        // The row as stored, so that the answer is what the next list reads.
        Account::try_from(stored).map(Made::First)
    }

    async fn update(
        &self,
        user: UserId,
        id: AccountId,
        change: AccountChange,
        at: OffsetDateTime,
    ) -> Result<Account, CapitalError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let account = locked_account(&mut transaction, user, id).await?;
        // An institution or a balance the stored kind does not take, or a correction past the
        // bounds, is refused here, and the dropped transaction has written nothing.
        let stored = store_account(&mut transaction, user, account.changed(change, at)?).await?;
        transaction.commit().await.map_err(database)?;
        Ok(stored)
    }

    async fn archive(
        &self,
        user: UserId,
        id: AccountId,
        at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let account = locked_account(&mut transaction, user, id).await?;
        // A balance other than 0 is refused here, and the dropped transaction has written nothing.
        limits::may_archive(account.balance)?;
        sqlx::query!(
            "UPDATE barras.accounts SET archived_at = $3 WHERE id = $1 AND user_id = $2",
            id.as_uuid(),
            user.as_uuid(),
            at,
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)
    }
}

/// The person's active account `id`, locked until the transaction ends, so that a write decides
/// on what it overwrites; another person's, an archived one or none answers `ACCOUNT_NOT_FOUND`.
pub(super) async fn locked_account(
    connection: &mut PgConnection,
    user: UserId,
    id: AccountId,
) -> Result<Account, CapitalError> {
    let row = sqlx::query_as!(
        AccountRow,
        "SELECT id, name, kind, institution, currency, balance, opening_balance, created_at, \
                    updated_at \
         FROM barras.accounts \
         WHERE id = $1 AND user_id = $2 AND archived_at IS NULL \
         FOR UPDATE",
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    Account::try_from(row.ok_or(CapitalError::AccountNotFound)?)
}

/// The person's active accounts `ids`, each once, locked as `locked_account` locks one, in the order
/// of their ids: the order is what keeps two writes that cross between two accounts from waiting for
/// each other (BAR-44 plan R4).
pub(super) async fn locked_accounts(
    connection: &mut PgConnection,
    user: UserId,
    mut ids: Vec<AccountId>,
) -> Result<Vec<Account>, CapitalError> {
    ids.sort_unstable();
    ids.dedup();
    let mut locked = Vec::with_capacity(ids.len());
    for id in ids {
        locked.push(locked_account(connection, user, id).await?);
    }
    Ok(locked)
}

/// The person's account `id`, archived or not, locked as `locked_account` locks one, and whether it
/// is archived: what the deletion of a movement gives back to (BAR-114 plan R7).
pub(super) async fn locked_account_or_archived(
    connection: &mut PgConnection,
    user: UserId,
    id: AccountId,
) -> Result<(Account, bool), CapitalError> {
    let row = sqlx::query!(
        r#"SELECT id, name, kind, institution, currency, balance, opening_balance, created_at,
                  updated_at, archived_at IS NOT NULL AS "archived!"
           FROM barras.accounts
           WHERE id = $1 AND user_id = $2
           FOR UPDATE"#,
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    let row = row.ok_or(CapitalError::AccountNotFound)?;
    let account = AccountRow {
        id: row.id,
        name: row.name,
        kind: row.kind,
        institution: row.institution,
        currency: row.currency,
        balance: row.balance,
        opening_balance: row.opening_balance,
        created_at: row.created_at,
        updated_at: row.updated_at,
    };
    Ok((account.try_into()?, row.archived))
}

/// Writes what a change of the person's account, locked, may have changed, and answers the row as
/// stored.
pub(super) async fn store_account(
    connection: &mut PgConnection,
    user: UserId,
    account: Account,
) -> Result<Account, CapitalError> {
    let row = AccountRow::from(account);
    let stored = sqlx::query_as!(
        AccountRow,
        "UPDATE barras.accounts \
         SET name = $3, institution = $4, balance = $5, opening_balance = $6, updated_at = $7 \
         WHERE id = $1 AND user_id = $2 \
         RETURNING id, name, kind, institution, currency, balance, opening_balance, created_at, \
                   updated_at",
        row.id,
        user.as_uuid(),
        row.name,
        row.institution,
        row.balance,
        row.opening_balance,
        row.updated_at,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    Account::try_from(stored)
}

/// A row of `barras.accounts`, without its person, whom every statement names, and its archive
/// time, which no account it answers holds.
pub(super) struct AccountRow {
    pub(super) id: Uuid,
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) institution: Option<String>,
    pub(super) currency: String,
    pub(super) balance: Decimal,
    pub(super) opening_balance: Option<Decimal>,
    pub(super) created_at: OffsetDateTime,
    pub(super) updated_at: OffsetDateTime,
}

impl From<Account> for AccountRow {
    fn from(account: Account) -> Self {
        Self {
            id: account.id.as_uuid(),
            name: account.name.as_str().to_owned(),
            kind: account.kind.code().to_owned(),
            institution: account
                .institution
                .map(|institution| institution.code().to_owned()),
            currency: account.currency.as_str().to_owned(),
            balance: account.balance.amount(),
            opening_balance: account.opening_balance.map(Balance::amount),
            created_at: account.created_at,
            updated_at: account.updated_at,
        }
    }
}

impl TryFrom<AccountRow> for Account {
    type Error = CapitalError;

    fn try_from(row: AccountRow) -> Result<Self, Self::Error> {
        let unreadable = || StoreError::Unreadable { table: TABLE };
        // A code is read as a stored answer is, so a retired one still reads; and a currency by
        // its shape alone, never against the list a person picks from, so one the table lists
        // and the list lacks still reads.
        Ok(Self {
            id: AccountId::from_uuid(row.id),
            name: Name::parse(&row.name).map_err(|_| unreadable())?,
            kind: fixed_code::read::<AccountKind>(&row.kind).map_err(|_| unreadable())?,
            institution: row
                .institution
                .as_deref()
                .map(fixed_code::read::<Institution>)
                .transpose()
                .map_err(|_| unreadable())?,
            currency: Currency::new(&row.currency).map_err(|_| unreadable())?,
            balance: Balance::new(row.balance).map_err(|_| unreadable())?,
            opening_balance: row
                .opening_balance
                .map(Balance::new)
                .transpose()
                .map_err(|_| unreadable())?,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn at() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
    }

    fn account(kind: AccountKind, institution: Option<Institution>) -> Account {
        Account {
            id: AccountId::generate(),
            name: Name::parse("Ahorros").unwrap(),
            kind,
            institution,
            currency: Currency::COP,
            balance: Balance::new(Decimal::new(-1_250_050, 2)).unwrap(),
            opening_balance: Some(Balance::new(Decimal::new(100, 2)).unwrap()),
            created_at: at(),
            updated_at: at() + time::Duration::minutes(5),
        }
    }

    #[test]
    fn an_account_of_every_kind_round_trips_through_its_row() {
        let accounts = [
            account(AccountKind::Bank, Some(Institution::Bancolombia)),
            account(AccountKind::Exchange, Some(Institution::Binance)),
            account(AccountKind::Broker, Some(Institution::Trii)),
            account(AccountKind::Cash, None),
            account(AccountKind::CreditCard, Some(Institution::Nu)),
        ];
        for account in accounts {
            let row = AccountRow::from(account.clone());
            assert_eq!(Account::try_from(row).unwrap(), account);
        }
    }

    #[test]
    fn a_row_holds_each_value_as_its_code_or_its_text() {
        let bank = account(AccountKind::Bank, Some(Institution::ScotiabankColpatria));
        let row = AccountRow::from(bank.clone());
        assert_eq!(row.id, bank.id.as_uuid());
        assert_eq!(row.name, "Ahorros");
        assert_eq!(row.kind, "bank");
        assert_eq!(row.institution.as_deref(), Some("scotiabank_colpatria"));
        assert_eq!(row.currency, "COP");
        assert_eq!(row.balance.to_string(), "-12500.50");
        assert_eq!(
            row.opening_balance.map(|opening| opening.to_string()),
            Some("1.00".to_owned())
        );
        assert_eq!(
            (row.created_at, row.updated_at),
            (bank.created_at, bank.updated_at)
        );
        let cash = AccountRow::from(account(AccountKind::Cash, None));
        assert_eq!((cash.kind.as_str(), cash.institution), ("cash", None));
    }

    #[test]
    fn a_stored_currency_the_list_lacks_reads() {
        let row = AccountRow {
            currency: "GBP".to_owned(),
            ..AccountRow::from(account(AccountKind::Cash, None))
        };
        let account = Account::try_from(row).unwrap();
        assert_eq!(account.currency, Currency::new("GBP").unwrap());
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut AccountRow); 9] = [
            |row| row.name = String::new(),
            |row| row.name = "ñ".repeat(65),
            |row| row.name = "   ".to_owned(),
            |row| row.name = "Ahorros\tUSD".to_owned(),
            |row| row.kind = "savings".to_owned(),
            |row| row.institution = Some("nubank".to_owned()),
            |row| row.currency = "cop".to_owned(),
            |row| row.balance = Decimal::new(1, 3),
            |row| row.opening_balance = Some(Decimal::new(1, 3)),
        ];
        for breaks in broken {
            let mut row = AccountRow::from(account(AccountKind::Bank, Some(Institution::Nu)));
            breaks(&mut row);
            let error = Account::try_from(row).unwrap_err();
            assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            assert_eq!(
                cause.as_deref(),
                Some("a row of barras.accounts cannot be read")
            );
        }
    }
}
