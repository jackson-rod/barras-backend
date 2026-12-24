//! What Home is put together from (BAR-22 spec §3.8; BAR-26 plan S2; BAR-44 plan R10; BAR-114 plan R10): a person's
//! active accounts and investments, the price each investment had at the end of a past day, the
//! snapshots of the baseline days, and the latest movements, transactions and transfers. Six
//! statements, each of them for the person alone, in one transaction that sees one moment: what is
//! recorded meanwhile shows in the figures and in the activity, or in neither.

use async_trait::async_trait;
use barras_capital::domain::account::{Account, AccountId};
use barras_capital::domain::activity::{
    ACTIVITY_LIMIT, MovementActivity, TransactionActivity, TransferActivity,
};
use barras_capital::domain::amount::Amount;
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::dashboard::{DayAmount, DaySum, StoredCapital};
use barras_capital::domain::dashboard_holding::PricedInvestment;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::investment::InvestmentId;
use barras_capital::domain::name::Name;
use barras_capital::domain::periods::{Periods, end_of};
use barras_capital::domain::quantity::UnitPrice;
use barras_capital::domain::transaction::TransactionId;
use barras_capital::domain::transfer::TransferId;
use barras_capital::ports::DashboardStore;
use barras_kernel::{Currency, UserId, fixed_code};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use time::Date;

use super::account_repository::AccountRow;
use super::investment_repository::{INVESTMENTS, InvestmentRow, MOVEMENTS, MovementRow};
use super::transaction_repository::{TABLE as TRANSACTIONS, category};
use super::transfer_repository::money;
use super::{StoreError, database};
use crate::Pools;

/// The table this repository alone reads a row of, as an unreadable one names it.
const SNAPSHOTS: &str = "capital_snapshots";

/// Every statement of the transaction sees what was committed when the first of them started; and
/// none can write, so that it runs on a replica.
const ONE_MOMENT: &str = "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY";

/// What a person has, on the read pool: Home is asked for again whenever something changes, and
/// stands for a moment, not for the write just made.
#[derive(Debug, Clone)]
pub struct CapitalDashboardRepository {
    pool: PgPool,
}

impl CapitalDashboardRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.read().clone(),
        }
    }
}

#[async_trait]
impl DashboardStore for CapitalDashboardRepository {
    async fn read(
        &self,
        user: UserId,
        baselines: Periods<Date>,
    ) -> Result<StoredCapital, CapitalError> {
        let mut moment = self.pool.begin_with(ONE_MOMENT).await.map_err(database)?;
        let stored = StoredCapital {
            accounts: accounts(&mut moment, user).await?,
            investments: investments(&mut moment, user, baselines).await?,
            snapshots: snapshots(&mut moment, user, baselines).await?,
            movements: movements(&mut moment, user).await?,
            transactions: transactions(&mut moment, user).await?,
            transfers: transfers(&mut moment, user).await?,
        };
        moment.commit().await.map_err(database)?;
        Ok(stored)
    }
}

async fn accounts(
    connection: &mut PgConnection,
    user: UserId,
) -> Result<Vec<Account>, CapitalError> {
    let rows = sqlx::query_as!(
        AccountRow,
        "SELECT id, name, kind, institution, currency, balance, opening_balance, created_at, \
                updated_at \
         FROM barras.accounts \
         WHERE user_id = $1 AND archived_at IS NULL \
         ORDER BY created_at, id",
        user.as_uuid(),
    )
    .fetch_all(connection)
    .await
    .map_err(database)?;
    rows.into_iter().map(Account::try_from).collect()
}

/// The person's active investments, each with the unit price of its latest movement with one before
/// the end of each baseline day. A bank product has no price to look for.
async fn investments(
    connection: &mut PgConnection,
    user: UserId,
    baselines: Periods<Date>,
) -> Result<Vec<PricedInvestment>, CapitalError> {
    let ends = baselines.map(end_of);
    let rows = sqlx::query!(
        r#"SELECT i.id, i.name, i.class, i.institution, i.currency, i.instrument_id, i.quantity,
                  i.last_price, i.value, i.created_at, i.updated_at,
                  CASE WHEN i.class <> 'bank' THEN (
                      SELECT m.unit_price FROM barras.investment_movements AS m
                      WHERE m.investment_id = i.id AND m.unit_price IS NOT NULL
                        AND m.occurred_at < $2
                      ORDER BY m.occurred_at DESC, m.id DESC LIMIT 1
                  ) END AS "one_day?",
                  CASE WHEN i.class <> 'bank' THEN (
                      SELECT m.unit_price FROM barras.investment_movements AS m
                      WHERE m.investment_id = i.id AND m.unit_price IS NOT NULL
                        AND m.occurred_at < $3
                      ORDER BY m.occurred_at DESC, m.id DESC LIMIT 1
                  ) END AS "seven_days?",
                  CASE WHEN i.class <> 'bank' THEN (
                      SELECT m.unit_price FROM barras.investment_movements AS m
                      WHERE m.investment_id = i.id AND m.unit_price IS NOT NULL
                        AND m.occurred_at < $4
                      ORDER BY m.occurred_at DESC, m.id DESC LIMIT 1
                  ) END AS "thirty_days?"
           FROM barras.investments AS i
           WHERE i.user_id = $1 AND i.archived_at IS NULL"#,
        user.as_uuid(),
        ends.one_day,
        ends.seven_days,
        ends.thirty_days,
    )
    .fetch_all(connection)
    .await
    .map_err(database)?;
    let priced = rows.into_iter().map(|row| {
        let past_prices = Periods {
            one_day: row.one_day,
            seven_days: row.seven_days,
            thirty_days: row.thirty_days,
        };
        let investment = InvestmentRow {
            id: row.id,
            name: row.name,
            class: row.class,
            institution: row.institution,
            currency: row.currency,
            instrument_id: row.instrument_id,
            quantity: row.quantity,
            last_price: row.last_price,
            value: row.value,
            created_at: row.created_at,
            updated_at: row.updated_at,
        };
        Ok(PricedInvestment {
            investment: investment.try_into()?,
            past_prices: past_prices.try_map(past_price)?,
        })
    });
    priced.collect()
}

fn past_price(stored: Option<Decimal>) -> Result<Option<UnitPrice>, StoreError> {
    let price = stored.map(UnitPrice::new).transpose();
    price.map_err(|_| StoreError::Unreadable { table: MOVEMENTS })
}

/// The person's snapshots of the baseline days, at most one per class and currency of each.
async fn snapshots(
    connection: &mut PgConnection,
    user: UserId,
    baselines: Periods<Date>,
) -> Result<Vec<DaySum>, CapitalError> {
    let Periods {
        one_day,
        seven_days,
        thirty_days,
    } = baselines;
    let rows = sqlx::query_as!(
        SnapshotRow,
        "SELECT day, class, currency, amount FROM barras.capital_snapshots \
         WHERE user_id = $1 AND day = ANY($2)",
        user.as_uuid(),
        &[one_day, seven_days, thirty_days],
    )
    .fetch_all(connection)
    .await
    .map_err(database)?;
    rows.into_iter().map(DaySum::try_from).collect()
}

/// The person's latest movements, those of archived investments included, without price updates,
/// which move no money.
async fn movements(
    connection: &mut PgConnection,
    user: UserId,
) -> Result<Vec<MovementActivity>, CapitalError> {
    let rows = sqlx::query!(
        "SELECT m.id, m.investment_id, i.name, i.class, i.currency, m.kind, m.occurred_at, \
                m.quantity, m.unit_price, m.amount, m.account_id, m.account_amount \
         FROM barras.investment_movements AS m \
         JOIN barras.investments AS i ON i.id = m.investment_id \
         WHERE m.user_id = $1 AND m.kind <> 'price_update' \
         ORDER BY m.occurred_at DESC, m.id DESC \
         LIMIT $2",
        user.as_uuid(),
        ACTIVITY_LIMIT as i64,
    )
    .fetch_all(connection)
    .await
    .map_err(database)?;
    let unreadable = || StoreError::Unreadable { table: INVESTMENTS };
    let movements = rows.into_iter().map(|row| {
        let movement = MovementRow {
            id: row.id,
            kind: row.kind,
            occurred_at: row.occurred_at,
            quantity: row.quantity,
            unit_price: row.unit_price,
            amount: row.amount,
            account_id: row.account_id,
            account_amount: row.account_amount,
        };
        Ok(MovementActivity {
            movement: movement.try_into()?,
            investment: InvestmentId::from_uuid(row.investment_id),
            name: Name::parse(&row.name).map_err(|_| unreadable())?,
            class: fixed_code::read::<AssetClass>(&row.class).map_err(|_| unreadable())?,
            currency: Currency::new(&row.currency).map_err(|_| unreadable())?,
        })
    });
    movements.collect()
}

/// The person's latest transactions, those of archived accounts included. The note stays where it
/// is: Home shows none.
async fn transactions(
    connection: &mut PgConnection,
    user: UserId,
) -> Result<Vec<TransactionActivity>, CapitalError> {
    let rows = sqlx::query!(
        "SELECT t.id, t.account_id, a.name, a.currency, t.kind, t.category_code, t.category_id, \
                t.amount, t.occurred_at \
         FROM barras.transactions AS t \
         JOIN barras.accounts AS a ON a.id = t.account_id \
         WHERE t.user_id = $1 \
         ORDER BY t.occurred_at DESC, t.id DESC \
         LIMIT $2",
        user.as_uuid(),
        ACTIVITY_LIMIT as i64,
    )
    .fetch_all(connection)
    .await
    .map_err(database)?;
    let unreadable = |table| StoreError::Unreadable { table };
    let transactions = rows.into_iter().map(|row| {
        let code = row.category_code.as_deref();
        Ok(TransactionActivity {
            id: TransactionId::from_uuid(row.id),
            account: AccountId::from_uuid(row.account_id),
            account_name: Name::parse(&row.name).map_err(|_| unreadable("accounts"))?,
            category: category(&row.kind, code, row.category_id)?,
            amount: Amount::new(row.amount).map_err(|_| unreadable(TRANSACTIONS))?,
            currency: Currency::new(&row.currency).map_err(|_| unreadable("accounts"))?,
            occurred_at: row.occurred_at,
        })
    });
    transactions.collect()
}

/// The person's latest transfers, those of archived accounts included, without their notes.
async fn transfers(
    connection: &mut PgConnection,
    user: UserId,
) -> Result<Vec<TransferActivity>, CapitalError> {
    let rows = sqlx::query!(
        "SELECT t.id, t.from_account_id, t.to_account_id, t.sent, t.received, t.occurred_at, \
                f.name AS from_name, f.currency AS sent_currency, \
                r.name AS to_name, r.currency AS received_currency \
         FROM barras.transfers AS t \
         JOIN barras.accounts AS f ON f.id = t.from_account_id \
         JOIN barras.accounts AS r ON r.id = t.to_account_id \
         WHERE t.user_id = $1 \
         ORDER BY t.occurred_at DESC, t.id DESC \
         LIMIT $2",
        user.as_uuid(),
        ACTIVITY_LIMIT as i64,
    )
    .fetch_all(connection)
    .await
    .map_err(database)?;
    let unreadable = || StoreError::Unreadable { table: "accounts" };
    let transfers = rows.into_iter().map(|row| {
        Ok(TransferActivity {
            id: TransferId::from_uuid(row.id),
            money: money(
                row.from_account_id,
                row.to_account_id,
                row.sent,
                row.received,
            )?,
            from_name: Name::parse(&row.from_name).map_err(|_| unreadable())?,
            to_name: Name::parse(&row.to_name).map_err(|_| unreadable())?,
            sent_currency: Currency::new(&row.sent_currency).map_err(|_| unreadable())?,
            received_currency: Currency::new(&row.received_currency).map_err(|_| unreadable())?,
            occurred_at: row.occurred_at,
        })
    });
    transfers.collect()
}

/// A row of `barras.capital_snapshots`, without its person, whom the statement names.
struct SnapshotRow {
    day: Date,
    class: String,
    currency: String,
    amount: Decimal,
}

impl TryFrom<SnapshotRow> for DaySum {
    type Error = CapitalError;

    fn try_from(row: SnapshotRow) -> Result<Self, Self::Error> {
        let unreadable = || StoreError::Unreadable { table: SNAPSHOTS };
        Ok(Self {
            day: row.day,
            class: fixed_code::read::<AssetClass>(&row.class).map_err(|_| unreadable())?,
            currency: Currency::new(&row.currency).map_err(|_| unreadable())?,
            amount: DayAmount::new(row.amount).map_err(|_| unreadable())?,
        })
    }
}
