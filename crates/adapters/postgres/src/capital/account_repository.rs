//! A person's accounts, in `barras.accounts` (BAR-23 plan S3, S5). Every statement names the
//! person's id beside the account's, so that no person reaches another's account, an archived one
//! reads as none, and every time it writes is the one the use case's clock gave, bound to the
//! statement, never the database's `now()`. Each write is one transaction that reads what it
//! decides on, locked, and decides with the domain's functions, as the module's fake does.

use async_trait::async_trait;
use barras_capital::domain::account::{Account, AccountChange, AccountId, NewAccount};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::account_name::AccountName;
use barras_capital::domain::balance::Balance;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::limits;
use barras_capital::ports::AccountStore;
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{Currency, Institution, UserId};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{StoreError, database};
use crate::Pools;

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "accounts";

/// The first key of a person's lock in `pg_advisory_xact_lock(int4, int4)`: `ACCT` in ASCII, so
/// that it never meets the jobs' `BARR` (`ingest::locks`). sqlx's migration lock takes the one-key
/// form, whose keys Postgres keeps apart from the two-key form's (BAR-23 plan S4).
const NAMESPACE: i32 = 0x4143_4354;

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
            "SELECT id, name, kind, institution, currency, balance, created_at, updated_at \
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

    async fn create(
        &self,
        user: UserId,
        new: NewAccount,
        at: OffsetDateTime,
    ) -> Result<Account, CapitalError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        // Two creates of one person at once would each count the accounts before the other's
        // insert, and both pass at 49: under the person's lock the second waits, then counts 50.
        sqlx::query!(
            "SELECT pg_advisory_xact_lock($1, $2)",
            NAMESPACE,
            person_key(user),
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        let active = sqlx::query_scalar!(
            r#"SELECT count(*) AS "active!" FROM barras.accounts
               WHERE user_id = $1 AND archived_at IS NULL"#,
            user.as_uuid(),
        )
        .fetch_one(&mut *transaction)
        .await
        .map_err(database)?;
        let active =
            usize::try_from(active).map_err(|_| StoreError::Unreadable { table: TABLE })?;
        // A person at the limit is refused here, and the dropped transaction has written nothing.
        limits::may_add(active)?;
        let row = AccountRow::from(new.open(at));
        let stored = sqlx::query_as!(
            AccountRow,
            "INSERT INTO barras.accounts \
                 (id, user_id, name, kind, institution, currency, balance, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
             RETURNING id, name, kind, institution, currency, balance, created_at, updated_at",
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
        .fetch_one(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)?;
        // The row as stored, so that the answer is what the next list reads.
        Account::try_from(stored)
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
        // An institution the stored kind does not take is refused here, and the dropped
        // transaction has written nothing.
        let row = AccountRow::from(account.changed(change, at)?);
        let stored = sqlx::query_as!(
            AccountRow,
            "UPDATE barras.accounts \
             SET name = $3, institution = $4, balance = $5, updated_at = $6 \
             WHERE id = $1 AND user_id = $2 \
             RETURNING id, name, kind, institution, currency, balance, created_at, updated_at",
            row.id,
            user.as_uuid(),
            row.name,
            row.institution,
            row.balance,
            row.updated_at,
        )
        .fetch_one(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)?;
        Account::try_from(stored)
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
async fn locked_account(
    connection: &mut PgConnection,
    user: UserId,
    id: AccountId,
) -> Result<Account, CapitalError> {
    let row = sqlx::query_as!(
        AccountRow,
        "SELECT id, name, kind, institution, currency, balance, created_at, updated_at \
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

/// The second key of a person's lock: the last four bytes of their id, big-endian, which are
/// random in a UUID v7. Two people who share them only wait for each other.
fn person_key(user: UserId) -> i32 {
    let [.., a, b, c, d] = *user.as_uuid().as_bytes();
    i32::from_be_bytes([a, b, c, d])
}

/// A row of `barras.accounts`, without its person, whom every statement names, and its archive
/// time, which no account it answers holds.
struct AccountRow {
    id: Uuid,
    name: String,
    kind: String,
    institution: Option<String>,
    currency: String,
    balance: Decimal,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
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
            name: AccountName::parse(&row.name).map_err(|_| unreadable())?,
            kind: fixed_code::read::<AccountKind>(&row.kind).map_err(|_| unreadable())?,
            institution: row
                .institution
                .as_deref()
                .map(fixed_code::read::<Institution>)
                .transpose()
                .map_err(|_| unreadable())?,
            currency: Currency::new(&row.currency).map_err(|_| unreadable())?,
            balance: Balance::new(row.balance).map_err(|_| unreadable())?,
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
            name: AccountName::parse("Ahorros").unwrap(),
            kind,
            institution,
            currency: Currency::COP,
            balance: Balance::new(Decimal::new(1_250_050, 2)).unwrap(),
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
        assert_eq!(row.balance.to_string(), "12500.50");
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
            |row| row.balance = Decimal::new(-1, 2),
            |row| row.balance = Decimal::new(1, 3),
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
