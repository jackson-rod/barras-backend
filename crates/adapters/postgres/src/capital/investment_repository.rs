//! A person's investments, in `barras.investments`, and each one's movements, in
//! `barras.investment_movements` (BAR-24 plan S6, S7, S8). Every statement on an investment names
//! the person's id beside the investment's, so that no person reaches another's, and an archived
//! one reads as none; a statement on movements follows the one that found their investment so.
//! Every time it writes is the one the use case's clock gave, bound to the statement, never the
//! database's `now()`.
//!
//! An investment's figures are those its movements give, so each write locks the investment's row
//! first: whatever it then reads and decides on, with the domain's functions as the module's fake
//! does, no other write changes before it commits. The two that may move the balance of an account,
//! `record` and `delete`, hold the person and the claim of the movement's id (`claims`) before it, and
//! the account after it, as every write of a balance does (BAR-114 plan R8).

use async_trait::async_trait;
use barras_capital::domain::account::AccountId;
use barras_capital::domain::amount::{Amount, Value};
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::claim::{Attempt, Made, RecordKind};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::holding::{self, Figures};
use barras_capital::domain::investment::{
    Investment, InvestmentChange, InvestmentId, NewInvestment,
};
use barras_capital::domain::limits;
use barras_capital::domain::movement::{Movement, MovementFigures, MovementId};
use barras_capital::domain::movement_account::{self, MovedAccount, NamedAccount};
use barras_capital::domain::movement_key::{self, MovementKey};
use barras_capital::domain::movement_kind::MovementKind;
use barras_capital::domain::name::Name;
use barras_capital::domain::place::Kept;
use barras_capital::domain::quantity::{HeldQuantity, Quantity, UnitPrice};
use barras_capital::ports::{InvestmentStore, Recorded, Unrecorded};
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{Currency, Institution, InstrumentId, Page, PageLimit, UserId};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::account_repository::{locked_account_or_archived, locked_accounts, store_account};
use super::{StoreError, database};
use crate::Pools;
use crate::claims::{Claimed, claiming, deleted, deleting};
use crate::person_lock::{Namespace, lock_person};

/// The tables the repository holds, as their unreadable rows name them.
pub(super) const INVESTMENTS: &str = "investments";
pub(super) const MOVEMENTS: &str = "investment_movements";

/// The person's investments and their movements, on the primary pool.
#[derive(Debug, Clone)]
pub struct CapitalInvestmentRepository {
    pool: PgPool,
}

impl CapitalInvestmentRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl InvestmentStore for CapitalInvestmentRepository {
    async fn list(&self, user: UserId) -> Result<Vec<Investment>, CapitalError> {
        let rows = sqlx::query_as!(
            InvestmentRow,
            "SELECT id, name, class, institution, currency, instrument_id, quantity, last_price, \
                    value, created_at, updated_at \
             FROM barras.investments \
             WHERE user_id = $1 AND archived_at IS NULL \
             ORDER BY created_at, id",
            user.as_uuid(),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter().map(Investment::try_from).collect()
    }

    async fn among(
        &self,
        user: UserId,
        ids: &[InvestmentId],
    ) -> Result<Vec<Kept<Investment>>, CapitalError> {
        let ids: Vec<Uuid> = ids.iter().map(InvestmentId::as_uuid).collect();
        let rows = sqlx::query!(
            "SELECT id, name, class, institution, currency, instrument_id, quantity, last_price, \
                    value, created_at, updated_at, \
                    archived_at IS NOT NULL AS \"is_archived!\" \
             FROM barras.investments \
             WHERE user_id = $1 AND id = ANY($2)",
            user.as_uuid(),
            &ids,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        let kept = rows.into_iter().map(|row| {
            let stored = InvestmentRow {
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
        attempt: Attempt<InvestmentId, NewInvestment>,
        at: OffsetDateTime,
    ) -> Result<Made<Investment>, CapitalError> {
        let id = attempt.id;
        let mut step = match claiming(&self.pool, user, &[(id.as_uuid(), &attempt.sent)]).await? {
            Claimed::First(step) => step,
            Claimed::Repeat(mut step) => {
                let investment = investment_as_it_is(&mut step, user, id).await?;
                return Ok(Made::Repeat(investment));
            }
        };
        let new = attempt.judged?;
        // Two creates of one person at once would each count the investments before the other's
        // insert, and both pass at 49, or at 199 in all: under the person's lock the second waits,
        // then counts one more.
        lock_person(&mut step, Namespace::Investments, user)
            .await
            .map_err(database)?;
        let made = sqlx::query!(
            r#"SELECT count(*) FILTER (WHERE archived_at IS NULL) AS "active!",
                      count(*) AS "all!"
               FROM barras.investments
               WHERE user_id = $1"#,
            user.as_uuid(),
        )
        .fetch_one(&mut *step)
        .await
        .map_err(database)?;
        let count = |rows: i64| {
            usize::try_from(rows).map_err(|_| StoreError::Unreadable { table: INVESTMENTS })
        };
        // A person at a limit is refused here, and the dropped step has written nothing.
        limits::may_add_investment(count(made.active)?, count(made.all)?)?;
        let row = InvestmentRow::from(new.open(at));
        let stored = sqlx::query_as!(
            InvestmentRow,
            "INSERT INTO barras.investments \
                 (id, user_id, name, class, institution, currency, instrument_id, quantity, \
                  last_price, value, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) \
             ON CONFLICT (id) DO NOTHING \
             RETURNING id, name, class, institution, currency, instrument_id, quantity, \
                       last_price, value, created_at, updated_at",
            row.id,
            user.as_uuid(),
            row.name,
            row.class,
            row.institution,
            row.currency,
            row.instrument_id,
            row.quantity,
            row.last_price,
            row.value,
            row.created_at,
            row.updated_at,
        )
        .fetch_optional(&mut *step)
        .await
        .map_err(database)?;
        // An investment made with no claim, as those before `barras.record_claims`, holds its id.
        let stored = stored.ok_or(CapitalError::RecordIdTaken)?;
        step.commit().await.map_err(database)?;
        // The row as stored, so that the answer is what the next list reads.
        Investment::try_from(stored).map(Made::First)
    }

    async fn update(
        &self,
        user: UserId,
        id: InvestmentId,
        change: InvestmentChange,
        at: OffsetDateTime,
    ) -> Result<Investment, CapitalError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let investment = locked_investment(&mut transaction, user, id).await?;
        // The link is weighed against the one the locked row holds: a link refused is refused
        // here, and the dropped transaction has written nothing.
        let row = InvestmentRow::from(investment.changed(change, at)?);
        let stored = sqlx::query_as!(
            InvestmentRow,
            "UPDATE barras.investments \
             SET name = $3, institution = $4, instrument_id = $5, updated_at = $6 \
             WHERE id = $1 AND user_id = $2 \
             RETURNING id, name, class, institution, currency, instrument_id, quantity, \
                       last_price, value, created_at, updated_at",
            row.id,
            user.as_uuid(),
            row.name,
            row.institution,
            row.instrument_id,
            row.updated_at,
        )
        .fetch_one(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)?;
        Investment::try_from(stored)
    }

    async fn archive(
        &self,
        user: UserId,
        id: InvestmentId,
        at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let investment = locked_investment(&mut transaction, user, id).await?;
        // One that still holds something is refused here, and the dropped transaction has written
        // nothing.
        limits::may_archive_investment(investment.quantity)?;
        sqlx::query!(
            "UPDATE barras.investments SET archived_at = $3 WHERE id = $1 AND user_id = $2",
            id.as_uuid(),
            user.as_uuid(),
            at,
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)
    }

    async fn record(
        &self,
        user: UserId,
        id: InvestmentId,
        attempt: Attempt<MovementId, Movement>,
        account: Option<NamedAccount>,
        at: OffsetDateTime,
    ) -> Result<Made<Recorded>, CapitalError> {
        let claim = attempt.id.as_uuid();
        let mut transaction = match claiming(&self.pool, user, &[(claim, &attempt.sent)]).await? {
            Claimed::First(step) => step,
            Claimed::Repeat(mut step) => {
                let recorded = recorded_as_it_is(&mut step, user, id, attempt.id).await;
                return recorded.map(Made::Repeat);
            }
        };
        let mut movement = attempt.judged?;
        let investment = locked_investment(&mut transaction, user, id).await?;
        let mut movements = movements_of(&mut transaction, id).await?;
        // A movement past the limit, or one that the others do not allow, is refused here, and the
        // dropped transaction has written nothing.
        let gone = deleted(&mut transaction, user, at).await?;
        limits::may_add_movement(movements.len(), gone)?;
        movements.push(movement);
        let figures = holding::replay(investment.class, &movements)?;
        let account = match account {
            Some(named) => {
                let locked = locked_accounts(&mut transaction, user, vec![named.id]).await?;
                let currency = investment.currency;
                let (kept, after) =
                    movement_account::record(movement, named, currency, &locked, at)?;
                movement = kept;
                Some(store_account(&mut transaction, user, after).await?)
            }
            None => None,
        };
        let row = MovementRow::from(movement);
        let stored = sqlx::query_as!(
            MovementRow,
            "INSERT INTO barras.investment_movements \
                 (id, investment_id, user_id, kind, occurred_at, quantity, unit_price, amount, \
                  created_at, account_id, account_amount) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
             ON CONFLICT (id) DO NOTHING \
             RETURNING id, kind, occurred_at, quantity, unit_price, amount, account_id, \
                       account_amount",
            row.id,
            id.as_uuid(),
            user.as_uuid(),
            row.kind,
            row.occurred_at,
            row.quantity,
            row.unit_price,
            row.amount,
            at,
            row.account_id,
            row.account_amount,
        )
        .fetch_optional(&mut *transaction)
        .await
        .map_err(database)?;
        // A movement made with no claim, as those before `barras.record_claims`, holds its id.
        let stored = stored.ok_or(CapitalError::RecordIdTaken)?;
        let investment = store_figures(&mut transaction, user, id, figures, at).await?;
        transaction.commit().await.map_err(database)?;
        Ok(Made::First(Recorded {
            movement: Movement::try_from(stored)?,
            investment: Investment::try_from(investment)?,
            account,
        }))
    }

    async fn delete(
        &self,
        user: UserId,
        id: InvestmentId,
        movement: MovementId,
        at: OffsetDateTime,
    ) -> Result<Unrecorded, CapitalError> {
        let kind = RecordKind::Movement;
        let mut transaction = deleting(&self.pool, user, kind, &[movement.as_uuid()], at).await?;
        let investment = locked_investment(&mut transaction, user, id).await?;
        let mut rest = movements_of(&mut transaction, id).await?;
        // A movement the investment does not have, or one that the rest cannot do without, is
        // refused here, and the dropped transaction has written nothing.
        let index = rest.iter().position(|kept| kept.id() == movement);
        let gone = rest.swap_remove(index.ok_or(CapitalError::MovementNotFound)?);
        let figures = holding::replay(investment.class, &rest)?;
        let account = match gone.account() {
            Some(moved) => {
                let (held, archived) =
                    locked_account_or_archived(&mut transaction, user, moved.id).await?;
                let after = movement_account::undo(&gone, held, archived, at)?;
                Some(store_account(&mut transaction, user, after).await?)
            }
            None => None,
        };
        sqlx::query!(
            "DELETE FROM barras.investment_movements WHERE id = $1 AND investment_id = $2",
            movement.as_uuid(),
            id.as_uuid(),
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        let investment = store_figures(&mut transaction, user, id, figures, at).await?;
        transaction.commit().await.map_err(database)?;
        Ok(Unrecorded {
            investment: Investment::try_from(investment)?,
            account,
        })
    }

    async fn movements(
        &self,
        user: UserId,
        id: InvestmentId,
        limit: PageLimit,
        after: Option<MovementKey>,
    ) -> Result<Page<Movement>, CapitalError> {
        // One statement finds the investment and reads its page, so the join is an outer one: an
        // investment with no movement to give answers a row of nulls, and no row means there is
        // none. The first page starts at a key past every other, rather than behind an
        // `$3 IS NULL OR`, which would keep the comparison out of the index in a plan made for any
        // parameters.
        let read = sqlx::query_as!(
            FoundRow,
            r#"SELECT m.id AS "id?", m.kind AS "kind?", m.occurred_at AS "occurred_at?",
                      m.quantity AS "quantity?", m.unit_price AS "unit_price?",
                      m.amount AS "amount?", m.account_id AS "account_id?",
                      m.account_amount AS "account_amount?"
               FROM barras.investments i
               LEFT JOIN LATERAL (
                   SELECT id, kind, occurred_at, quantity, unit_price, amount, account_id,
                          account_amount
                   FROM barras.investment_movements
                   WHERE investment_id = i.id
                     AND (occurred_at, id)
                         < (COALESCE($3, 'infinity'::timestamptz),
                            COALESCE($4, 'ffffffff-ffff-ffff-ffff-ffffffffffff'::uuid))
                   ORDER BY occurred_at DESC, id DESC
                   LIMIT $5
               ) m ON true
               WHERE i.id = $1 AND i.user_id = $2 AND i.archived_at IS NULL
               ORDER BY m.occurred_at DESC, m.id DESC"#,
            id.as_uuid(),
            user.as_uuid(),
            after.map(MovementKey::occurred_at),
            after.map(|after| after.id().as_uuid()),
            i64::from(limit.get()) + 1,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        if read.is_empty() {
            return Err(CapitalError::InvestmentNotFound);
        }
        let movements = read
            .into_iter()
            .filter_map(FoundRow::movement)
            .map(Movement::try_from)
            .collect::<Result<_, _>>()?;
        movement_key::page_of(movements, limit)
    }
}

/// The person's active investment `id`, locked until the transaction ends, so that a write decides
/// on what it overwrites; another person's, an archived one or none answers
/// `INVESTMENT_NOT_FOUND`.
async fn locked_investment(
    connection: &mut PgConnection,
    user: UserId,
    id: InvestmentId,
) -> Result<Investment, CapitalError> {
    let row = sqlx::query_as!(
        InvestmentRow,
        "SELECT id, name, class, institution, currency, instrument_id, quantity, last_price, \
                value, created_at, updated_at \
         FROM barras.investments \
         WHERE id = $1 AND user_id = $2 AND archived_at IS NULL \
         FOR UPDATE",
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    Investment::try_from(row.ok_or(CapitalError::InvestmentNotFound)?)
}

/// The person's investment `id` as it is now, archived or not, its row locked, for the repeat of
/// what made it or moved it.
async fn investment_as_it_is(
    connection: &mut PgConnection,
    user: UserId,
    id: InvestmentId,
) -> Result<Investment, CapitalError> {
    let row = sqlx::query_as!(
        InvestmentRow,
        "SELECT id, name, class, institution, currency, instrument_id, quantity, last_price, \
                value, created_at, updated_at \
         FROM barras.investments \
         WHERE id = $1 AND user_id = $2 \
         FOR UPDATE",
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    Investment::try_from(row.ok_or(CapitalError::InvestmentNotFound)?)
}

/// The movement of the person's investment, with it and its account as they are now, archived or
/// not, for the repeat that holds its claim. It locks in the order of every write.
async fn recorded_as_it_is(
    connection: &mut PgConnection,
    user: UserId,
    id: InvestmentId,
    movement: MovementId,
) -> Result<Recorded, CapitalError> {
    let investment = investment_as_it_is(connection, user, id).await?;
    let row = sqlx::query_as!(
        MovementRow,
        "SELECT id, kind, occurred_at, quantity, unit_price, amount, account_id, account_amount \
         FROM barras.investment_movements \
         WHERE id = $1 AND investment_id = $2",
        movement.as_uuid(),
        id.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    let movement = Movement::try_from(row.ok_or(CapitalError::MovementNotFound)?)?;
    let account = match movement.account() {
        Some(moved) => Some(
            locked_account_or_archived(connection, user, moved.id)
                .await?
                .0,
        ),
        None => None,
    };
    Ok(Recorded {
        movement,
        investment,
        account,
    })
}

/// Every movement of an investment whose row the transaction has locked, in no order: the replay
/// sorts them. It is a statement of its own, after the lock's, since one that waited for the lock
/// would read the movements as they were before the wait.
async fn movements_of(
    connection: &mut PgConnection,
    id: InvestmentId,
) -> Result<Vec<Movement>, CapitalError> {
    let rows = sqlx::query_as!(
        MovementRow,
        "SELECT id, kind, occurred_at, quantity, unit_price, amount, account_id, account_amount \
         FROM barras.investment_movements \
         WHERE investment_id = $1",
        id.as_uuid(),
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    rows.into_iter().map(Movement::try_from).collect()
}

/// Writes what the movements of a locked investment now give, and answers its row as stored.
async fn store_figures(
    connection: &mut PgConnection,
    user: UserId,
    id: InvestmentId,
    figures: Figures,
    at: OffsetDateTime,
) -> Result<InvestmentRow, CapitalError> {
    sqlx::query_as!(
        InvestmentRow,
        "UPDATE barras.investments \
         SET quantity = $3, last_price = $4, value = $5, updated_at = $6 \
         WHERE id = $1 AND user_id = $2 \
         RETURNING id, name, class, institution, currency, instrument_id, quantity, \
                   last_price, value, created_at, updated_at",
        id.as_uuid(),
        user.as_uuid(),
        figures.quantity.decimal(),
        figures.last_price.map(UnitPrice::decimal),
        figures.value.amount(),
        at,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)
}

/// A row of `barras.investments`, without its person, whom every statement names, and its archive
/// time, which no investment it answers holds.
pub(super) struct InvestmentRow {
    pub(super) id: Uuid,
    pub(super) name: String,
    pub(super) class: String,
    pub(super) institution: String,
    pub(super) currency: String,
    pub(super) instrument_id: Option<Uuid>,
    pub(super) quantity: Decimal,
    pub(super) last_price: Option<Decimal>,
    pub(super) value: Decimal,
    pub(super) created_at: OffsetDateTime,
    pub(super) updated_at: OffsetDateTime,
}

impl From<Investment> for InvestmentRow {
    fn from(investment: Investment) -> Self {
        Self {
            id: investment.id.as_uuid(),
            name: investment.name.as_str().to_owned(),
            class: investment.class.code().to_owned(),
            institution: investment.institution.code().to_owned(),
            currency: investment.currency.as_str().to_owned(),
            instrument_id: investment.instrument.as_ref().map(InstrumentId::as_uuid),
            quantity: investment.quantity.decimal(),
            last_price: investment.last_price.map(UnitPrice::decimal),
            value: investment.value.amount(),
            created_at: investment.created_at,
            updated_at: investment.updated_at,
        }
    }
}

impl TryFrom<InvestmentRow> for Investment {
    type Error = CapitalError;

    fn try_from(row: InvestmentRow) -> Result<Self, Self::Error> {
        let unreadable = || StoreError::Unreadable { table: INVESTMENTS };
        // A code is read as a stored answer is, so a retired one still reads; and a currency by
        // its shape alone, never against the list a person picks from, so one the table lists
        // and the list lacks still reads.
        Ok(Self {
            id: InvestmentId::from_uuid(row.id),
            name: Name::parse(&row.name).map_err(|_| unreadable())?,
            class: fixed_code::read::<AssetClass>(&row.class).map_err(|_| unreadable())?,
            institution: fixed_code::read::<Institution>(&row.institution)
                .map_err(|_| unreadable())?,
            currency: Currency::new(&row.currency).map_err(|_| unreadable())?,
            instrument: row.instrument_id.map(InstrumentId::from_uuid),
            quantity: HeldQuantity::new(row.quantity).map_err(|_| unreadable())?,
            last_price: row
                .last_price
                .map(UnitPrice::new)
                .transpose()
                .map_err(|_| unreadable())?,
            value: Value::new(row.value).map_err(|_| unreadable())?,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

/// A row of `barras.investment_movements`, without its investment and its person, whom the
/// statements name, and the time it was recorded, which no movement shows.
pub(super) struct MovementRow {
    pub(super) id: Uuid,
    pub(super) kind: String,
    pub(super) occurred_at: OffsetDateTime,
    pub(super) quantity: Option<Decimal>,
    pub(super) unit_price: Option<Decimal>,
    pub(super) amount: Option<Decimal>,
    pub(super) account_id: Option<Uuid>,
    pub(super) account_amount: Option<Decimal>,
}

impl From<Movement> for MovementRow {
    fn from(movement: Movement) -> Self {
        let (quantity, unit_price, amount) = match movement.figures() {
            MovementFigures::Trade {
                quantity,
                unit_price,
            } => (Some(quantity.decimal()), Some(unit_price.decimal()), None),
            MovementFigures::Price { unit_price } => (None, Some(unit_price.decimal()), None),
            MovementFigures::Cash { amount } => (None, None, Some(amount.amount())),
        };
        Self {
            id: movement.id().as_uuid(),
            kind: movement.kind().code().to_owned(),
            occurred_at: movement.occurred_at(),
            quantity,
            unit_price,
            amount,
            account_id: movement.account().map(|moved| moved.id.as_uuid()),
            account_amount: movement.account().map(|moved| moved.amount.amount()),
        }
    }
}

impl TryFrom<MovementRow> for Movement {
    type Error = CapitalError;

    fn try_from(row: MovementRow) -> Result<Self, Self::Error> {
        let unreadable = || StoreError::Unreadable { table: MOVEMENTS };
        let quantity = row.quantity.map(Quantity::new).transpose();
        let unit_price = row.unit_price.map(UnitPrice::new).transpose();
        let amount = row.amount.map(Amount::new).transpose();
        let figures = match (
            quantity.map_err(|_| unreadable())?,
            unit_price.map_err(|_| unreadable())?,
            amount.map_err(|_| unreadable())?,
        ) {
            (Some(quantity), Some(unit_price), None) => MovementFigures::Trade {
                quantity,
                unit_price,
            },
            (None, Some(unit_price), None) => MovementFigures::Price { unit_price },
            (None, None, Some(amount)) => MovementFigures::Cash { amount },
            _ => return Err(unreadable().into()),
        };
        let kind = fixed_code::read::<MovementKind>(&row.kind).map_err(|_| unreadable())?;
        // Figures that are not the kind's are refused here, and so is an account it does not name.
        let id = MovementId::from_uuid(row.id);
        let movement = Self::new(id, kind, row.occurred_at, figures).map_err(|_| unreadable())?;
        match (row.account_id, row.account_amount) {
            (Some(id), Some(amount)) => {
                let moved = MovedAccount {
                    id: AccountId::from_uuid(id),
                    amount: Value::new(amount).map_err(|_| unreadable())?,
                };
                Ok(movement.moving(moved).map_err(|_| unreadable())?)
            }
            (None, None) => Ok(movement),
            _ => Err(unreadable().into()),
        }
    }
}

/// A row of the page's statement: a movement, or only nulls for an investment with none to give.
struct FoundRow {
    id: Option<Uuid>,
    kind: Option<String>,
    occurred_at: Option<OffsetDateTime>,
    quantity: Option<Decimal>,
    unit_price: Option<Decimal>,
    amount: Option<Decimal>,
    account_id: Option<Uuid>,
    account_amount: Option<Decimal>,
}

impl FoundRow {
    fn movement(self) -> Option<MovementRow> {
        Some(MovementRow {
            id: self.id?,
            kind: self.kind?,
            occurred_at: self.occurred_at?,
            quantity: self.quantity,
            unit_price: self.unit_price,
            amount: self.amount,
            account_id: self.account_id,
            account_amount: self.account_amount,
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

    fn unit_price(text: &str) -> UnitPrice {
        UnitPrice::parse(text).unwrap()
    }

    fn investment(class: AssetClass, last_price: Option<UnitPrice>) -> Investment {
        Investment {
            id: InvestmentId::generate(),
            name: Name::parse("Bitcoin").unwrap(),
            class,
            institution: Institution::ScotiabankColpatria,
            currency: Currency::COP,
            instrument: Some(InstrumentId::generate()),
            quantity: HeldQuantity::new(Decimal::new(15, 1)).unwrap(),
            last_price,
            value: Value::new(Decimal::new(1_250_050, 2)).unwrap(),
            created_at: at(),
            updated_at: at() + time::Duration::minutes(5),
        }
    }

    fn trade() -> MovementFigures {
        MovementFigures::Trade {
            quantity: Quantity::parse("1.5").unwrap(),
            unit_price: unit_price("8333.67"),
        }
    }

    fn price() -> MovementFigures {
        MovementFigures::Price {
            unit_price: unit_price("8333.67"),
        }
    }

    fn cash() -> MovementFigures {
        MovementFigures::Cash {
            amount: Amount::new(Decimal::new(35, 0)).unwrap(),
        }
    }

    fn movement(kind: MovementKind, figures: MovementFigures) -> Movement {
        Movement::new(MovementId::generate(), kind, at(), figures).unwrap()
    }

    #[test]
    fn an_investment_of_every_class_round_trips_through_its_row() {
        for class in AssetClass::ALL {
            for last_price in [None, Some(unit_price("0")), Some(unit_price("8333.67"))] {
                let linked = investment(*class, last_price);
                let unlinked = Investment {
                    instrument: None,
                    ..linked.clone()
                };
                for investment in [linked, unlinked] {
                    let row = InvestmentRow::from(investment.clone());
                    assert_eq!(Investment::try_from(row).unwrap(), investment);
                }
            }
        }
    }

    #[test]
    fn a_movement_of_every_kind_round_trips_through_its_row() {
        for (kind, figures) in [
            (MovementKind::Buy, trade()),
            (MovementKind::Sell, trade()),
            (MovementKind::PriceUpdate, price()),
            (MovementKind::Dividend, cash()),
            (MovementKind::Deposit, cash()),
            (MovementKind::Withdrawal, cash()),
            (MovementKind::Interest, cash()),
        ] {
            let movement = movement(kind, figures);
            let row = MovementRow::from(movement);
            assert_eq!(Movement::try_from(row).unwrap(), movement);
        }
    }

    #[test]
    fn an_investment_s_row_holds_each_value_as_its_code_or_its_text() {
        let stocks = investment(AssetClass::Stocks, Some(unit_price("8333.67")));
        let row = InvestmentRow::from(stocks.clone());
        assert_eq!(row.id, stocks.id.as_uuid());
        assert_eq!(row.name, "Bitcoin");
        assert_eq!(row.class, "stocks");
        assert_eq!(row.institution, "scotiabank_colpatria");
        assert_eq!(row.currency, "COP");
        assert_eq!(
            row.instrument_id,
            stocks.instrument.as_ref().map(InstrumentId::as_uuid)
        );
        assert_eq!(row.quantity.to_string(), "1.5");
        assert_eq!(row.last_price, Some(Decimal::new(833_367, 2)));
        assert_eq!(row.value.to_string(), "12500.50");
        assert_eq!(
            (row.created_at, row.updated_at),
            (stocks.created_at, stocks.updated_at)
        );
    }

    #[test]
    fn a_movement_s_row_holds_its_kind_s_figures_and_nulls_for_the_others() {
        let quantity = Some(Decimal::new(15, 1));
        let unit_price = Some(Decimal::new(833_367, 2));
        for (movement, kind, figures) in [
            (
                movement(MovementKind::Sell, trade()),
                "sell",
                (quantity, unit_price, None),
            ),
            (
                movement(MovementKind::PriceUpdate, price()),
                "price_update",
                (None, unit_price, None),
            ),
            (
                movement(MovementKind::Interest, cash()),
                "interest",
                (None, None, Some(Decimal::new(35, 0))),
            ),
        ] {
            let row = MovementRow::from(movement);
            assert_eq!(row.id, movement.id().as_uuid());
            assert_eq!(row.kind, kind);
            assert_eq!(row.occurred_at, at());
            assert_eq!((row.quantity, row.unit_price, row.amount), figures);
        }
    }

    #[test]
    fn a_stored_currency_the_list_lacks_reads() {
        let row = InvestmentRow {
            currency: "GBP".to_owned(),
            ..InvestmentRow::from(investment(AssetClass::Bank, None))
        };
        let investment = Investment::try_from(row).unwrap();
        assert_eq!(investment.currency, Currency::new("GBP").unwrap());
    }

    fn assert_unreadable(error: &CapitalError, sentence: &str) {
        assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
        let cause = std::error::Error::source(error).map(ToString::to_string);
        assert_eq!(cause.as_deref(), Some(sentence));
    }

    #[test]
    fn an_investment_s_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut InvestmentRow); 9] = [
            |row| row.name = String::new(),
            |row| row.class = "gold".to_owned(),
            |row| row.institution = "nubank".to_owned(),
            |row| row.currency = "cop".to_owned(),
            |row| row.quantity = Decimal::new(-1, 18),
            |row| row.quantity = Decimal::new(1, 19),
            |row| row.last_price = Some(Decimal::new(-1, 2)),
            |row| row.value = Decimal::new(-1, 2),
            |row| row.value = Decimal::new(1, 3),
        ];
        for breaks in broken {
            let mut row = InvestmentRow::from(investment(AssetClass::Crypto, None));
            breaks(&mut row);
            assert_unreadable(
                &Investment::try_from(row).unwrap_err(),
                "a row of barras.investments cannot be read",
            );
        }
    }

    #[test]
    fn a_movement_s_account_round_trips_through_its_row() {
        let moved = MovedAccount {
            id: AccountId::generate(),
            amount: Value::new(Decimal::new(1_050, 2)).unwrap(),
        };
        let movement = movement(MovementKind::Buy, trade()).moving(moved).unwrap();
        let row = MovementRow::from(movement);
        assert_eq!(row.account_id, Some(moved.id.as_uuid()));
        assert_eq!(row.account_amount, Some(Decimal::new(1_050, 2)));
        assert_eq!(Movement::try_from(row).unwrap(), movement);
    }

    #[test]
    fn a_movement_s_row_with_a_value_its_type_refuses_or_another_kind_s_figures_is_unreadable() {
        let broken: [fn(&mut MovementRow); 13] = [
            |row| row.kind = "transfer".to_owned(),
            |row| row.quantity = Some(Decimal::ZERO),
            |row| row.unit_price = Some(Decimal::new(-1, 2)),
            |row| row.amount = Some(Decimal::ZERO),
            // A buy with an amount too, with no quantity, with no price, and with no figure.
            |row| row.amount = Some(Decimal::ONE),
            |row| row.quantity = None,
            |row| row.unit_price = None,
            |row| (row.quantity, row.unit_price) = (None, None),
            |row| row.kind = "deposit".to_owned(),
            // An account without its amount, an amount alone, one below 0, and a kind that names
            // none.
            |row| row.account_id = Some(Uuid::nil()),
            |row| row.account_amount = Some(Decimal::ONE),
            |row| {
                row.account_id = Some(Uuid::nil());
                row.account_amount = Some(Decimal::NEGATIVE_ONE);
            },
            |row| {
                (row.kind, row.quantity) = ("price_update".to_owned(), None);
                row.account_id = Some(Uuid::nil());
                row.account_amount = Some(Decimal::ONE);
            },
        ];
        for breaks in broken {
            let mut row = MovementRow::from(movement(MovementKind::Buy, trade()));
            breaks(&mut row);
            assert_unreadable(
                &Movement::try_from(row).unwrap_err(),
                "a row of barras.investment_movements cannot be read",
            );
        }
    }
}
