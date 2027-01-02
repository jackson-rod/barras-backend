//! `PushTicketStore` on `barras.push_tickets`, on the primary pool: a job reads what the sends wrote
//! (BAR-57 plan R11).

use async_trait::async_trait;
use barras_kernel::SessionId;
use barras_settings::domain::errors::SettingsError;
use barras_settings::domain::push_ticket::{PushTicket, PushTicketId};
use barras_settings::ports::PushTicketStore;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{StoreError, database};
use crate::Pools;

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "push_tickets";

/// The messages taken whose receipt is still to be read.
#[derive(Debug, Clone)]
pub struct PushTicketRepository {
    pool: PgPool,
}

impl PushTicketRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

struct TicketRow {
    id: String,
    session_id: Uuid,
    sent_at: OffsetDateTime,
}

impl From<&PushTicket> for TicketRow {
    fn from(ticket: &PushTicket) -> Self {
        Self {
            id: ticket.id.as_str().to_owned(),
            session_id: ticket.session.as_uuid(),
            sent_at: ticket.sent_at,
        }
    }
}

impl TryFrom<TicketRow> for PushTicket {
    type Error = SettingsError;

    fn try_from(row: TicketRow) -> Result<Self, SettingsError> {
        Ok(Self {
            id: PushTicketId::new(&row.id).map_err(|_| StoreError::Unreadable { table: TABLE })?,
            session: SessionId::from_uuid(row.session_id),
            sent_at: row.sent_at,
        })
    }
}

#[async_trait]
impl PushTicketStore for PushTicketRepository {
    async fn keep(&self, tickets: &[PushTicket]) -> Result<(), SettingsError> {
        let mut ids = Vec::with_capacity(tickets.len());
        let mut sessions = Vec::with_capacity(tickets.len());
        let mut times = Vec::with_capacity(tickets.len());
        for row in tickets.iter().map(TicketRow::from) {
            ids.push(row.id);
            sessions.push(row.session_id);
            times.push(row.sent_at);
        }
        // From the sessions' own rows, held so that none goes before the insert ends, which would
        // fail the foreign key. One that a purge holds is skipped rather than waited for (ADR-0045).
        sqlx::query!(
            "WITH sent AS (
                 SELECT given.id, s.id AS session_id, given.sent_at
                 FROM UNNEST($1::text[], $2::uuid[], $3::timestamptz[])
                          AS given (id, session_id, sent_at)
                 JOIN barras.sessions s ON s.id = given.session_id
                 FOR KEY SHARE OF s SKIP LOCKED
             )
             INSERT INTO barras.push_tickets (id, session_id, sent_at)
             SELECT id, session_id, sent_at FROM sent
             ON CONFLICT (id) DO NOTHING",
            &ids,
            &sessions,
            &times,
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn due(
        &self,
        sent_by: OffsetDateTime,
        after: Option<&PushTicket>,
        limit: u16,
    ) -> Result<Vec<PushTicket>, SettingsError> {
        let (after_time, after_id) = after
            .map(TicketRow::from)
            .map(|row| (row.sent_at, row.id))
            .unzip();
        let rows = sqlx::query_as!(
            TicketRow,
            "SELECT id, session_id, sent_at
             FROM barras.push_tickets
             WHERE sent_at <= $1
               AND ($2::timestamptz IS NULL OR (sent_at, id) > ($2, $3::text))
             ORDER BY sent_at, id
             LIMIT $4",
            sent_by,
            after_time,
            after_id,
            i64::from(limit),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter().map(PushTicket::try_from).collect()
    }

    async fn forget(&self, tickets: &[PushTicket]) -> Result<(), SettingsError> {
        let ids: Vec<&str> = tickets.iter().map(|ticket| ticket.id.as_str()).collect();
        sqlx::query!(
            "WITH read AS (
                 SELECT id FROM barras.push_tickets WHERE id = ANY($1::text[])
                 FOR UPDATE SKIP LOCKED
             )
             DELETE FROM barras.push_tickets t USING read WHERE t.id = read.id",
            &ids as &[&str],
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn prune(&self, sent_by: OffsetDateTime) -> Result<u64, SettingsError> {
        let deleted = sqlx::query!(
            "WITH old AS (
                 SELECT id FROM barras.push_tickets WHERE sent_at <= $1
                 FOR UPDATE SKIP LOCKED
             )
             DELETE FROM barras.push_tickets t USING old WHERE t.id = old.id",
            sent_by,
        )
        .execute(&self.pool)
        .await
        .map_err(database)?
        .rows_affected();
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    #[test]
    fn a_ticket_round_trips_through_its_row_and_an_odd_id_is_unreadable() {
        let ticket = PushTicket {
            id: PushTicketId::new("0193f6a0-0000-7000-8000-000000000001").unwrap(),
            session: SessionId::generate(),
            sent_at: OffsetDateTime::UNIX_EPOCH,
        };
        let mut row = TicketRow::from(&ticket);
        assert_eq!(PushTicket::try_from(row).unwrap(), ticket);

        row = TicketRow::from(&ticket);
        row.id = "two words".to_owned();
        let error = PushTicket::try_from(row).unwrap_err();
        assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
    }
}
