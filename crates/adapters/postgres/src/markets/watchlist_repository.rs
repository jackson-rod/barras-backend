//! `WatchlistStore` on `barras.watchlists` and `barras.watchlist_items`, on the primary pool: a
//! person reads their lists right after a write, and the lock that holds them to the limit must be
//! taken where the inserts land. Every statement names the person's id, so that no one reaches
//! another's.
//!
//! A write takes its locks in the order of `claims`: the person, the claim, the lock that counts
//! what they have of Pro's tracker, then the list's row. Its instruments are written under that row.

use async_trait::async_trait;
use barras_kernel::claim::RecordKind;
use barras_kernel::{InstrumentId, UserId};
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::claim::{Attempt, Made};
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::market_listing::SPARKLINE_CLOSES;
use barras_markets::domain::watchlist::{
    WatchedInstruments, WatchedMarkets, Watchlist, WatchlistDetails, WatchlistId, WatchlistName,
    may_add,
};
use barras_markets::ports::WatchlistStore;
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::market_repository::{MarketRow, listings};
use super::{database, unreadable};
use crate::Pools;
use crate::claims::{Claimed, claiming, deleted, deleting};
use crate::person_lock::{Namespace, lock_person, step_holding};

/// The table of the lists, as its unreadable rows name it.
const TABLE: &str = "watchlists";

/// Each person's lists.
#[derive(Debug, Clone)]
pub struct MarketsWatchlistRepository {
    pool: PgPool,
}

impl MarketsWatchlistRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

/// A list with its instruments, in their order.
struct WatchlistRow {
    id: Uuid,
    name: String,
    instruments: Vec<Uuid>,
}

impl TryFrom<WatchlistRow> for Watchlist {
    type Error = MarketsError;

    fn try_from(row: WatchlistRow) -> Result<Self, MarketsError> {
        let ids = row.instruments.into_iter().map(InstrumentId::from_uuid);
        Ok(Self {
            id: WatchlistId::from_uuid(row.id),
            details: WatchlistDetails {
                name: WatchlistName::parse(&row.name).map_err(|_| unreadable(TABLE))?,
                instruments: WatchedInstruments::new(ids.collect())
                    .map_err(|_| unreadable(TABLE))?,
            },
        })
    }
}

/// The person's list, read under the step that made or found it.
async fn find(
    step: &mut PgConnection,
    user: UserId,
    id: WatchlistId,
) -> Result<Watchlist, MarketsError> {
    let row = sqlx::query_as!(
        WatchlistRow,
        r#"SELECT id, name,
                  ARRAY(SELECT instrument_id FROM barras.watchlist_items
                        WHERE watchlist_id = list.id ORDER BY position) AS "instruments!"
           FROM barras.watchlists AS list WHERE id = $1 AND user_id = $2"#,
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(step)
    .await
    .map_err(database)?;
    row.ok_or(MarketsError::WatchlistNotFound)?.try_into()
}

/// Writes the instruments of a list that holds none, in their order, or refuses one that does not
/// exist: the step is then dropped, and nothing of it stays.
async fn fill(
    step: &mut PgConnection,
    id: WatchlistId,
    instruments: &WatchedInstruments,
) -> Result<(), MarketsError> {
    let ids = instruments.ids().iter();
    let ids: Vec<Uuid> = ids.map(|id| id.as_uuid()).collect();
    let written = sqlx::query!(
        "INSERT INTO barras.watchlist_items (watchlist_id, position, instrument_id) \
         SELECT $1, chosen.position, instrument.id \
         FROM unnest($2::uuid[]) WITH ORDINALITY AS chosen (id, position) \
         JOIN barras.instruments AS instrument ON instrument.id = chosen.id",
        id.as_uuid(),
        &ids,
    )
    .execute(step)
    .await
    .map_err(database)?;
    if written.rows_affected() != ids.len() as u64 {
        return Err(MarketsError::InstrumentNotFound);
    }
    Ok(())
}

/// How many lists the person has, for a step that holds their lock.
async fn count(step: &mut PgConnection, user: UserId) -> Result<usize, MarketsError> {
    let kept = sqlx::query_scalar!(
        r#"SELECT count(*) AS "kept!" FROM barras.watchlists WHERE user_id = $1"#,
        user.as_uuid(),
    )
    .fetch_one(step)
    .await
    .map_err(database)?;
    usize::try_from(kept).map_err(|_| unreadable(TABLE))
}

/// Refuses another list unless the person may make it, and keeps every other write that counts theirs
/// out until the step ends.
async fn make_room(
    step: &mut PgConnection,
    user: UserId,
    at: OffsetDateTime,
) -> Result<(), MarketsError> {
    lock_person(step, Namespace::StockTracker, user)
        .await
        .map_err(database)?;
    may_add(count(step, user).await?, deleted(step, user, at).await?)
}

#[async_trait]
impl WatchlistStore for MarketsWatchlistRepository {
    async fn list(&self, user: UserId) -> Result<WatchedMarkets, MarketsError> {
        // With no limit of its own: `create` keeps a person to theirs.
        let rows = sqlx::query_as!(
            WatchlistRow,
            r#"SELECT id, name,
                      ARRAY(SELECT instrument_id FROM barras.watchlist_items
                            WHERE watchlist_id = list.id ORDER BY position) AS "instruments!"
               FROM barras.watchlists AS list WHERE user_id = $1
               ORDER BY created_at, id"#,
            user.as_uuid(),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        let lists: Vec<Watchlist> = rows
            .into_iter()
            .map(Watchlist::try_from)
            .collect::<Result<_, _>>()?;
        // Asked for by the ids just read, and not by the person, so that the answer holds every
        // instrument of these lists though a write comes between. One is never deleted.
        let held = lists.iter().flat_map(|list| list.details.instruments.ids());
        let held: Vec<Uuid> = held.map(|id| id.as_uuid()).collect();
        // The listing is that of `MarketsMarketRepository::page`, the delisted ones included.
        let rows = sqlx::query_as!(
            MarketRow,
            r#"SELECT instrument.id, instrument.symbol, instrument.name, instrument.class,
                      instrument.currency, instrument.onboarding_code,
                      instrument.delisted_at, instrument.source,
                      quote.price AS "price?", quote.change_24h AS "change_24h?",
                      quote.high_24h AS "high_24h?", quote.low_24h AS "low_24h?",
                      quote.volume_24h AS "volume_24h?",
                      quote.quote_volume_24h AS "quote_volume_24h?", quote.at AS "at?",
                      recent.closes AS "closes!: Vec<Decimal>"
               FROM barras.instruments AS instrument
               LEFT JOIN barras.quotes_latest AS quote ON quote.instrument_id = instrument.id
               CROSS JOIN LATERAL (
                   SELECT COALESCE(array_agg(newest.close ORDER BY newest.starts_at), '{}')
                          AS closes
                   FROM (
                       SELECT bar.starts_at, bar.close
                       FROM barras.market_bars AS bar
                       WHERE bar.instrument_id = instrument.id AND bar.interval = $2
                       ORDER BY bar.starts_at DESC
                       LIMIT $3
                   ) AS newest
               ) AS recent
               WHERE instrument.id = ANY($1)
               ORDER BY instrument.name, instrument.id"#,
            &held,
            BarInterval::Hour.code(),
            i64::from(SPARKLINE_CLOSES),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        Ok(WatchedMarkets {
            lists,
            instruments: listings(rows)?,
        })
    }

    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<WatchlistId, WatchlistDetails>,
        at: OffsetDateTime,
    ) -> Result<Made<Watchlist>, MarketsError> {
        let Attempt { id, sent, judged } = attempt;
        let mut step = match claiming(&self.pool, user, &[(id.as_uuid(), &sent)]).await? {
            Claimed::First(step) => step,
            Claimed::Repeat(mut step) => return find(&mut step, user, id).await.map(Made::Repeat),
        };
        let details = judged?;
        make_room(&mut step, user, at).await?;
        sqlx::query!(
            "INSERT INTO barras.watchlists (id, user_id, name, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $4)",
            id.as_uuid(),
            user.as_uuid(),
            details.name.as_str(),
            at,
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        fill(&mut step, id, &details.instruments).await?;
        step.commit().await.map_err(database)?;
        Ok(Made::First(Watchlist { id, details }))
    }

    async fn edit(
        &self,
        user: UserId,
        list: Watchlist,
        at: OffsetDateTime,
    ) -> Result<Watchlist, MarketsError> {
        let (mut step, _) = step_holding(&self.pool, user).await.map_err(database)?;
        // It locks the list's row, so that two changes at once go one after the other.
        let changed = sqlx::query!(
            "UPDATE barras.watchlists SET name = $3, updated_at = $4 WHERE id = $1 AND user_id = $2",
            list.id.as_uuid(),
            user.as_uuid(),
            list.details.name.as_str(),
            at,
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        if changed.rows_affected() == 0 {
            return Err(MarketsError::WatchlistNotFound);
        }
        sqlx::query!(
            "DELETE FROM barras.watchlist_items WHERE watchlist_id = $1",
            list.id.as_uuid(),
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        fill(&mut step, list.id, &list.details.instruments).await?;
        step.commit().await.map_err(database)?;
        Ok(list)
    }

    async fn delete(
        &self,
        user: UserId,
        id: WatchlistId,
        at: OffsetDateTime,
    ) -> Result<(), MarketsError> {
        let ids = [id.as_uuid()];
        let mut step = deleting(&self.pool, user, RecordKind::Watchlist, &ids, at).await?;
        let gone = sqlx::query!(
            "DELETE FROM barras.watchlists WHERE id = $1 AND user_id = $2",
            id.as_uuid(),
            user.as_uuid(),
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        // The step dropped leaves no claim of a list that was not there.
        if gone.rows_affected() == 0 {
            return Err(MarketsError::WatchlistNotFound);
        }
        step.commit().await.map_err(database)
    }
}
