//! `FavoriteStore` on `barras.favorites`, on the primary pool: a person lists their favourites
//! right after starring one, and the lock that holds them to the limit must be taken where the
//! inserts land. Every statement names the person's id, so that no one reaches another's.

use async_trait::async_trait;
use barras_kernel::{InstrumentId, UserId};
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::favorite::{self, Held, Star};
use barras_markets::domain::market_listing::{MarketListing, SPARKLINE_CLOSES};
use barras_markets::ports::FavoriteStore;
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::OffsetDateTime;

use super::market_repository::{MarketRow, listings};
use super::{StoreError, database};
use crate::Pools;
use crate::person_lock::{Namespace, lock_person};

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "favorites";

/// Each person's favourites.
#[derive(Debug, Clone)]
pub struct MarketsFavoriteRepository {
    pool: PgPool,
}

impl MarketsFavoriteRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl FavoriteStore for MarketsFavoriteRepository {
    async fn list(&self, user: UserId) -> Result<Vec<MarketListing>, MarketsError> {
        // The listing is that of `MarketsMarketRepository::page`, the delisted ones included. With
        // no limit of its own: `star` keeps a person to theirs.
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
               FROM barras.favorites AS favorite
               JOIN barras.instruments AS instrument ON instrument.id = favorite.instrument_id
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
               WHERE favorite.user_id = $1
               ORDER BY favorite.created_at DESC, favorite.instrument_id"#,
            user.as_uuid(),
            BarInterval::Hour.code(),
            i64::from(SPARKLINE_CLOSES),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        listings(rows)
    }

    async fn is_starred(
        &self,
        user: UserId,
        instrument: InstrumentId,
    ) -> Result<bool, MarketsError> {
        sqlx::query_scalar!(
            r#"SELECT EXISTS (
                   SELECT FROM barras.favorites WHERE user_id = $1 AND instrument_id = $2
               ) AS "starred!""#,
            user.as_uuid(),
            instrument.as_uuid(),
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)
    }

    async fn star(
        &self,
        user: UserId,
        instrument: InstrumentId,
        at: OffsetDateTime,
    ) -> Result<(), MarketsError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        // Two stars of one person at once would each count the favourites before the other's
        // insert, and both pass at 49: under the person's lock the second waits, then counts 50.
        lock_person(&mut transaction, Namespace::Favorites, user)
            .await
            .map_err(database)?;
        let row = sqlx::query!(
            r#"SELECT EXISTS (
                          SELECT FROM barras.favorites WHERE user_id = $1 AND instrument_id = $2
                      ) AS "starred!",
                      EXISTS (
                          SELECT FROM barras.instruments WHERE id = $2 AND delisted_at IS NULL
                      ) AS "listed!",
                      (SELECT count(*) FROM barras.favorites WHERE user_id = $1) AS "favorites!""#,
            user.as_uuid(),
            instrument.as_uuid(),
        )
        .fetch_one(&mut *transaction)
        .await
        .map_err(database)?;
        let held = Held {
            starred: row.starred,
            listed: row.listed,
            favorites: usize::try_from(row.favorites)
                .map_err(|_| StoreError::Unreadable { table: TABLE })?,
        };
        // A star refused, or kept already, ends here, and the dropped transaction has written
        // nothing.
        if favorite::star(held)? == Star::Kept {
            return Ok(());
        }
        sqlx::query!(
            "INSERT INTO barras.favorites (user_id, instrument_id, created_at) VALUES ($1, $2, $3)",
            user.as_uuid(),
            instrument.as_uuid(),
            at,
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)
    }

    async fn unstar(&self, user: UserId, instrument: InstrumentId) -> Result<(), MarketsError> {
        sqlx::query!(
            "DELETE FROM barras.favorites WHERE user_id = $1 AND instrument_id = $2",
            user.as_uuid(),
            instrument.as_uuid(),
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }
}
