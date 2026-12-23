//! `HeadlineStore` on `barras.headlines` and `barras.headline_instruments`. Each method is one
//! statement.

use std::collections::HashMap;

use async_trait::async_trait;
use barras_kernel::InstrumentId;
use barras_news::domain::errors::NewsError;
use barras_news::domain::headline::{Headline, HeadlineId, ListedHeadline, TaggedHeadline};
use barras_news::ports::HeadlineStore;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{StoreError, database};
use crate::Pools;

/// The headlines, each with its tags.
#[derive(Debug, Clone)]
pub struct HeadlineRepository {
    primary: PgPool,
    read: PgPool,
}

impl HeadlineRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            primary: pools.primary().clone(),
            read: pools.read().clone(),
        }
    }
}

#[async_trait]
impl HeadlineStore for HeadlineRepository {
    async fn record(
        &self,
        headlines: &[TaggedHeadline],
        fetched_at: OffsetDateTime,
    ) -> Result<u64, NewsError> {
        let mut columns = HeadlineColumns::default();
        for one in headlines {
            columns.push(HeadlineId::generate(), one);
        }
        // A link given twice has an id each time, and only the one stored comes back, so the tags of
        // the other find no headline. The order by link is for two runs at once: each waits for the
        // links the other holds, and in one order neither holds what the other waits for. The place
        // after it makes the first of two alike the one that stays.
        let stored = sqlx::query_scalar!(
            r#"WITH stored AS (
                   INSERT INTO barras.headlines
                       (id, source, title, link, section, published_at, fetched_at)
                   SELECT given.id, given.source, given.title, given.link, given.section,
                          given.published_at, $7
                   FROM UNNEST($1::uuid[], $2::text[], $3::text[], $4::text[], $5::text[],
                               $6::timestamptz[]) WITH ORDINALITY
                        AS given (id, source, title, link, section, published_at, place)
                   ORDER BY given.link, given.place
                   ON CONFLICT (link) DO NOTHING
                   RETURNING id
               ), tagged AS (
                   INSERT INTO barras.headline_instruments (headline_id, instrument_id)
                   SELECT tag.headline_id, tag.instrument_id
                   FROM UNNEST($8::uuid[], $9::uuid[]) AS tag (headline_id, instrument_id)
                   JOIN stored ON stored.id = tag.headline_id
               )
               SELECT count(*) AS "stored!" FROM stored"#,
            &columns.ids,
            &columns.sources,
            &columns.titles,
            &columns.links,
            &columns.sections as &[Option<String>],
            &columns.published,
            fetched_at,
            &columns.tagged,
            &columns.instruments,
        )
        .fetch_one(&self.primary)
        .await
        .map_err(database)?;
        Ok(stored.unsigned_abs())
    }

    async fn newest(
        &self,
        instrument: Option<InstrumentId>,
        after: Option<HeadlineId>,
        limit: u32,
    ) -> Result<Vec<ListedHeadline>, NewsError> {
        let after = after.map(|id| id.as_uuid());
        let limit = i64::from(limit);
        // Each statement chooses its headlines first, in a subquery with the limit, so that the tags
        // are read of those alone. A headline that is not there has no place, and nothing compares
        // with none. Two statements, since one that took the instrument or none would keep the
        // planner from starting at the tags, the short way to an instrument seldom named.
        let rows = match instrument {
            None => {
                sqlx::query_as!(
                    HeadlineRow,
                    r#"SELECT page.id, page.title, page.link, page.published_at,
                              tags.ids AS "instruments!"
                       FROM (
                           SELECT headline.id, headline.title, headline.link, headline.published_at
                           FROM barras.headlines AS headline
                           WHERE $1::uuid IS NULL
                              OR (headline.published_at, headline.id)
                                 < (SELECT start.published_at, start.id
                                    FROM barras.headlines AS start
                                    WHERE start.id = $1)
                           ORDER BY headline.published_at DESC, headline.id DESC
                           LIMIT $2
                       ) AS page
                       CROSS JOIN LATERAL (
                           SELECT COALESCE(array_agg(tag.instrument_id ORDER BY tag.instrument_id),
                                           '{}') AS ids
                           FROM barras.headline_instruments AS tag
                           WHERE tag.headline_id = page.id
                       ) AS tags
                       ORDER BY page.published_at DESC, page.id DESC"#,
                    after,
                    limit,
                )
                .fetch_all(&self.read)
                .await
            }
            Some(instrument) => {
                sqlx::query_as!(
                    HeadlineRow,
                    r#"SELECT page.id, page.title, page.link, page.published_at,
                              tags.ids AS "instruments!"
                       FROM (
                           SELECT headline.id, headline.title, headline.link, headline.published_at
                           FROM barras.headline_instruments AS named
                           JOIN barras.headlines AS headline ON headline.id = named.headline_id
                           WHERE named.instrument_id = $3
                             AND ($1::uuid IS NULL
                                  OR (headline.published_at, headline.id)
                                     < (SELECT start.published_at, start.id
                                        FROM barras.headlines AS start
                                        WHERE start.id = $1))
                           ORDER BY headline.published_at DESC, headline.id DESC
                           LIMIT $2
                       ) AS page
                       CROSS JOIN LATERAL (
                           SELECT COALESCE(array_agg(tag.instrument_id ORDER BY tag.instrument_id),
                                           '{}') AS ids
                           FROM barras.headline_instruments AS tag
                           WHERE tag.headline_id = page.id
                       ) AS tags
                       ORDER BY page.published_at DESC, page.id DESC"#,
                    after,
                    limit,
                    instrument.as_uuid(),
                )
                .fetch_all(&self.read)
                .await
            }
        }
        .map_err(database)?;
        let listed = rows.into_iter().map(ListedHeadline::try_from);
        Ok(listed.collect::<Result<_, _>>()?)
    }

    async fn tagged_counts(
        &self,
        published_after: OffsetDateTime,
    ) -> Result<HashMap<InstrumentId, u32>, NewsError> {
        // A count past what the column's 4 bytes hold fails the statement, as no table of
        // headlines makes one.
        let rows = sqlx::query!(
            r#"SELECT tag.instrument_id, count(*)::int4 AS "headlines!"
               FROM barras.headlines AS headline
               JOIN barras.headline_instruments AS tag ON tag.headline_id = headline.id
               WHERE headline.published_at > $1
               GROUP BY tag.instrument_id"#,
            published_after,
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        let counts = rows.into_iter().map(|row| {
            let instrument = InstrumentId::from_uuid(row.instrument_id);
            (instrument, row.headlines.unsigned_abs())
        });
        Ok(counts.collect())
    }
}

/// The headlines of a run as the arrays the insert takes, one value of each per headline, and their
/// tags, one value of each of the last two per tag.
#[derive(Debug, Default)]
struct HeadlineColumns {
    ids: Vec<Uuid>,
    sources: Vec<String>,
    titles: Vec<String>,
    links: Vec<String>,
    sections: Vec<Option<String>>,
    published: Vec<OffsetDateTime>,
    tagged: Vec<Uuid>,
    instruments: Vec<Uuid>,
}

impl HeadlineColumns {
    fn push(&mut self, id: HeadlineId, one: &TaggedHeadline) {
        let headline = &one.headline;
        self.ids.push(id.as_uuid());
        self.sources.push(headline.source().to_owned());
        self.titles.push(headline.title().to_owned());
        self.links.push(headline.link().to_owned());
        self.sections.push(headline.section().map(str::to_owned));
        self.published.push(headline.published_at());
        for instrument in &one.instruments {
            self.tagged.push(id.as_uuid());
            self.instruments.push(instrument.as_uuid());
        }
    }
}

/// A headline as a page reads it, with the instruments it is tagged with, by id. Neither its source
/// nor its section is read: its link tells both.
#[derive(Debug, Clone, PartialEq)]
struct HeadlineRow {
    id: Uuid,
    title: String,
    link: String,
    published_at: OffsetDateTime,
    instruments: Vec<Uuid>,
}

impl From<ListedHeadline> for HeadlineRow {
    fn from(listed: ListedHeadline) -> Self {
        let headline = &listed.headline;
        Self {
            id: listed.id.as_uuid(),
            title: headline.title().to_owned(),
            link: headline.link().to_owned(),
            published_at: headline.published_at(),
            instruments: listed.instruments.iter().map(|id| id.as_uuid()).collect(),
        }
    }
}

impl TryFrom<HeadlineRow> for ListedHeadline {
    type Error = StoreError;

    fn try_from(row: HeadlineRow) -> Result<Self, Self::Error> {
        let headline = Headline::new(&row.title, &row.link, row.published_at)
            .map_err(|_| StoreError::Unreadable)?;
        let instruments = row.instruments.into_iter().map(InstrumentId::from_uuid);
        Ok(Self {
            id: HeadlineId::from_uuid(row.id),
            headline,
            instruments: instruments.collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> HeadlineRow {
        HeadlineRow {
            id: Uuid::from_u128(1),
            title: "¿El dólar baja?".to_owned(),
            link: "https://www.elespectador.com/economia/el-dolar-baja/".to_owned(),
            published_at: OffsetDateTime::UNIX_EPOCH,
            instruments: vec![Uuid::from_u128(2), Uuid::from_u128(3)],
        }
    }

    #[test]
    fn a_headline_round_trips_through_its_row() {
        let listed = ListedHeadline::try_from(row()).unwrap();
        assert_eq!(listed.headline.section(), Some("economia"));
        assert_eq!(HeadlineRow::from(listed), row());
    }

    #[test]
    fn a_row_with_a_value_the_domain_refuses_is_unreadable() {
        let broken: [fn(&mut HeadlineRow); 2] = [
            |row| row.title.clear(),
            |row| row.link = "https://example.com/economia/a/".to_owned(),
        ];
        for breaks in broken {
            let mut row = row();
            breaks(&mut row);
            let refused = ListedHeadline::try_from(row).unwrap_err();
            assert!(matches!(refused, StoreError::Unreadable), "{refused}");
        }
    }
}
