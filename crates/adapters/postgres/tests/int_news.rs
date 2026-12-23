//! The headlines in Postgres, against a real one in a container of each test's own: a link kept
//! once, with its first title and tags, whether it comes again later, twice in one batch or in two
//! runs at once; every headline the domain takes, which the tables take too, and what the domain
//! refuses, which they refuse; the page, whole or of one instrument, across equal dates; the pool of
//! each method; how many of a time name each
//! instrument; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::collections::HashMap;
use std::num::NonZeroU32;

use barras_adapter_postgres::{DatabaseUrl, HeadlineRepository, Pools, migrate};
use barras_kernel::{AppError, InstrumentId};
use barras_news::domain::headline::{Headline, HeadlineId, ListedHeadline, TaggedHeadline};
use barras_news::ports::HeadlineStore;
use barras_testkit::{PostgresContainer, closed_port};
use sqlx::{Connection, PgConnection};
use time::macros::datetime;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const NOW: OffsetDateTime = datetime!(2026-12-23 15:00 UTC);
const ORIGIN: &str = "https://www.elespectador.com/";

/// Two instruments of no catalog: news' tables hold any id (BAR-32 spec §3.21).
const BITCOIN: InstrumentId = instrument(0x1);
const ETHER: InstrumentId = instrument(0x2);

const fn instrument(n: u128) -> InstrumentId {
    InstrumentId::from_uuid(Uuid::from_u128(
        0x0190_0000_0000_7000_8000_0000_0000_0000 + n,
    ))
}

struct Stored {
    container: PostgresContainer,
    url: DatabaseUrl,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        Self { container, url }
    }

    /// The repository whose read pool reaches nothing, so that every test shows that a run writes on
    /// the primary alone.
    fn ingest(&self) -> HeadlineRepository {
        HeadlineRepository::new(&pools(&self.url, &out_of_reach()))
    }

    /// The repository whose primary pool reaches nothing, so that every test shows that a page is
    /// read on the read pool alone.
    fn api(&self) -> HeadlineRepository {
        HeadlineRepository::new(&pools(&out_of_reach(), &self.url))
    }

    async fn record(&self, headlines: &[TaggedHeadline]) -> u64 {
        self.ingest().record(headlines, NOW).await.unwrap()
    }

    async fn newest(
        &self,
        instrument: Option<InstrumentId>,
        after: Option<HeadlineId>,
        limit: u32,
    ) -> Vec<ListedHeadline> {
        let read = self.api().newest(instrument, after, limit).await;
        read.unwrap()
    }

    /// Returns once a session of the database waits for a lock.
    async fn someone_waits_for_a_lock(&self) {
        let mut watcher = PgConnection::connect(self.container.url()).await.unwrap();
        let mut waiting = 0;
        for _ in 0..500 {
            waiting = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .fetch_one(&mut watcher)
            .await
            .unwrap();
            if waiting == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(waiting, 1_i64, "the sessions waiting for a lock");
    }
}

fn pools(primary: &DatabaseUrl, read: &DatabaseUrl) -> Pools {
    Pools::new("int_news", primary, read, NonZeroU32::new(2).unwrap())
}

/// A URL at which no database answers.
fn out_of_reach() -> DatabaseUrl {
    let port = closed_port();
    DatabaseUrl::parse(&format!("postgres://barras:secret@127.0.0.1:{port}/barras")).unwrap()
}

fn tagged(
    title: &str,
    path: &str,
    published_at: OffsetDateTime,
    instruments: &[InstrumentId],
) -> TaggedHeadline {
    TaggedHeadline {
        headline: Headline::new(title, &format!("{ORIGIN}{path}"), published_at).unwrap(),
        instruments: instruments.to_vec(),
    }
}

fn titles(listed: &[ListedHeadline]) -> Vec<&str> {
    listed.iter().map(|one| one.headline.title()).collect()
}

#[tokio::test]
async fn a_headline_is_read_as_it_was_kept_with_its_tags_by_id() {
    let stored = Stored::start().await;
    let dollar = tagged("¿El dólar baja?", "economia/dolar/", NOW, &[]);
    let earlier = NOW - Duration::hours(1);
    let crypto = tagged("Bitcóin y éter", "portada", earlier, &[ETHER, BITCOIN]);

    let new = stored.record(&[crypto.clone(), dollar.clone()]).await;

    assert_eq!(new, 2);
    let listed = stored.newest(None, None, 50).await;
    let read: Vec<_> = listed.iter().map(|one| one.headline.clone()).collect();
    assert_eq!(read, [dollar.headline, crypto.headline]);
    let tags: Vec<_> = listed.iter().map(|one| one.instruments.clone()).collect();
    assert_eq!(tags, [vec![], vec![BITCOIN, ETHER]]);
    // What no page answers from its column, since the link tells both.
    let columns = "SELECT source || ' ' || COALESCE(section, 'none') || ' ' \
                       || (fetched_at = '2026-12-23 15:00Z') \
                   FROM barras.headlines ORDER BY published_at DESC";
    assert_eq!(
        stored.container.psql(columns),
        "el_espectador economia true\nel_espectador none true"
    );
}

#[tokio::test]
async fn a_link_seen_again_keeps_its_first_title_date_and_tags() {
    let stored = Stored::start().await;
    let first = tagged("Bitcoin sube", "economia/a/", NOW, &[BITCOIN]);
    assert_eq!(stored.record(std::slice::from_ref(&first)).await, 1);

    let later = NOW + Duration::hours(1);
    let corrected = tagged("Ether sube", "economia/a/", later, &[ETHER]);
    let other = tagged("El dólar baja", "economia/b/", later, &[]);

    assert_eq!(stored.record(&[corrected, other]).await, 1);
    let listed = stored.newest(None, None, 50).await;
    assert_eq!(titles(&listed), ["El dólar baja", "Bitcoin sube"]);
    assert_eq!(listed[1].headline, first.headline);
    assert_eq!(listed[1].instruments, [BITCOIN]);
}

#[tokio::test]
async fn a_link_twice_in_one_batch_is_kept_once_as_it_came_first() {
    let stored = Stored::start().await;

    let new = stored
        .record(&[
            tagged("Primero", "economia/a/", NOW, &[BITCOIN]),
            tagged("Otro", "economia/0/", NOW - Duration::hours(1), &[]),
            tagged("Segundo", "economia/a/", NOW, &[BITCOIN, ETHER]),
        ])
        .await;

    assert_eq!(new, 2);
    let listed = stored.newest(None, None, 50).await;
    assert_eq!(titles(&listed), ["Primero", "Otro"]);
    assert_eq!(listed[0].instruments, [BITCOIN]);
}

/// The second run meets the first one's link before the first commits, so it waits for it, and then
/// passes over it.
#[tokio::test]
async fn two_runs_at_once_keep_a_link_once() {
    let stored = Stored::start().await;
    let mut first = PgConnection::connect(stored.container.url()).await.unwrap();
    let insert = "BEGIN; \
        INSERT INTO barras.headlines (id, source, title, link, section, published_at, fetched_at) \
            VALUES (uuidv7(), 'el_espectador', 'Primero', \
                    'https://www.elespectador.com/economia/a/', 'economia', now(), now())";
    sqlx::raw_sql(insert).execute(&mut first).await.unwrap();

    let headlines = [
        tagged("Segundo", "economia/a/", NOW, &[BITCOIN]),
        tagged("Otro", "economia/b/", NOW, &[ETHER]),
    ];
    let (new, ()) = tokio::join!(stored.record(&headlines), async {
        stored.someone_waits_for_a_lock().await;
        sqlx::raw_sql("COMMIT").execute(&mut first).await.unwrap();
    });

    assert_eq!(new, 1);
    assert_eq!(stored.newest(Some(BITCOIN), None, 50).await, []);
    let others = stored.newest(Some(ETHER), None, 50).await;
    assert_eq!(titles(&others), ["Otro"]);
    let every = stored.newest(None, None, 50).await;
    assert_eq!(every.len(), 2);
}

/// Each run holds a link the other wants next, unless both take the links in one order.
#[tokio::test]
async fn two_runs_with_the_same_links_in_opposite_orders_both_end() {
    let stored = Stored::start().await;
    let ingest = stored.ingest();
    let mut headlines: Vec<_> = (0..500)
        .map(|n| tagged("a", &format!("economia/{n}/"), NOW, &[BITCOIN]))
        .collect();
    let forwards = headlines.clone();
    headlines.reverse();

    let (one, two) = tokio::join!(
        ingest.record(&forwards, NOW),
        ingest.record(&headlines, NOW)
    );

    assert_eq!(one.unwrap() + two.unwrap(), 500);
}

#[tokio::test]
async fn a_batch_with_nothing_stores_nothing() {
    let stored = Stored::start().await;
    assert_eq!(stored.record(&[]).await, 0);
    assert_eq!(stored.newest(None, None, 50).await, []);
}

/// A CHECK stricter than the domain would fail the statement, and so every headline of its batch.
#[tokio::test]
async fn the_tables_take_every_headline_the_domain_takes() {
    let stored = Stored::start().await;
    let longest_link = "a".repeat(2_048 - ORIGIN.len());
    let longest_section = format!("{}/a", "a".repeat(64));
    let longest_title = "ñ".repeat(300);
    let headlines = [
        ("a", "AZaz09-._~:/?#[]@!$&'()*+,;=%C3%B1"),
        ("a", longest_link.as_str()),
        ("a", longest_section.as_str()),
        ("a", "mundo-24/a"),
        ("a", ""),
        (longest_title.as_str(), "economia/a/"),
        ("«¿Qué?» 100 % – “sí”… 🚀", "economia/b/"),
    ]
    .map(|(title, path)| tagged(title, path, NOW, &[]));

    assert_eq!(stored.record(&headlines).await, 7);
    let mut read: Vec<_> = stored
        .newest(None, None, 50)
        .await
        .into_iter()
        .map(|one| one.headline)
        .collect();
    let mut expected = headlines.map(|one| one.headline);
    read.sort_by(|a, b| a.link().cmp(b.link()));
    expected.sort_by(|a, b| a.link().cmp(b.link()));
    assert_eq!(read, expected);
}

/// SQLSTATE 23514 is `check_violation`. A row the domain refuses would fail every page that meets it.
#[tokio::test]
async fn the_tables_refuse_what_the_domain_refuses() {
    let stored = Stored::start().await;
    let mut connection = PgConnection::connect(stored.container.url()).await.unwrap();
    let link = |path: &str| format!("{ORIGIN}{path}");
    let too_long = (link(&"a".repeat(2_049 - ORIGIN.len())), "a".repeat(301));
    let good = link("economia/a/");
    let mut rows = vec![("el_espectador", too_long.1.clone(), good.clone(), None)];
    rows.push(("el_espectador", "a".to_owned(), too_long.0, None));
    rows.push(("another", "a".to_owned(), good.clone(), None));
    for title in ["", " a", "a\u{a0}", "a\nb", "a\u{202E}b"] {
        rows.push(("el_espectador", title.to_owned(), good.clone(), None));
    }
    for refused in [
        "http://www.elespectador.com/a".to_owned(),
        "https://www.elespectador.com".to_owned(),
        "https://wwwxelespectador.com/a".to_owned(),
        link("a b"),
        link("ñ"),
        link("a\\"),
        link("a\n"),
        link("a^"),
    ] {
        rows.push(("el_espectador", "a".to_owned(), refused, None));
    }
    for section in ["", "Economia", "a_b", &"a".repeat(65)] {
        let section = Some(section.to_owned());
        rows.push(("el_espectador", "a".to_owned(), good.clone(), section));
    }

    for (source, title, link, section) in rows {
        let refused = sqlx::query(
            "INSERT INTO barras.headlines \
                 (id, source, title, link, section, published_at, fetched_at) \
             VALUES (uuidv7(), $1, $2, $3, $4, now(), now())",
        )
        .bind(source)
        .bind(&title)
        .bind(&link)
        .bind(&section)
        .execute(&mut connection)
        .await
        .unwrap_err();
        let code = refused.as_database_error().and_then(|error| error.code());
        let row = format!("{source} {title:?} {link:?} {section:?}");
        assert_eq!(code.as_deref(), Some("23514"), "{row}");
    }
}

#[tokio::test]
async fn the_pages_follow_each_other_across_equal_dates_without_a_gap_or_a_repeat() {
    let stored = Stored::start().await;
    let hours = [2, 1, 1, 1, 1, 0];
    let headlines: Vec<_> = hours
        .iter()
        .enumerate()
        .map(|(n, hours)| {
            let tags: &[_] = if n % 2 == 0 { &[BITCOIN, ETHER] } else { &[] };
            let at = NOW + Duration::hours(*hours);
            tagged(&n.to_string(), &format!("economia/{n}/"), at, tags)
        })
        .collect();
    stored.record(&headlines).await;

    let whole = stored.newest(None, None, 50).await;
    assert_eq!(whole.len(), 6);
    let place = |one: &ListedHeadline| (one.headline.published_at(), one.id);
    assert!(whole.windows(2).all(|two| place(&two[0]) > place(&two[1])));

    let bitcoins: Vec<_> = whole
        .iter()
        .filter(|one| one.instruments.contains(&BITCOIN))
        .cloned()
        .collect();
    assert_eq!(bitcoins.len(), 3);
    for (instrument, expected) in [(None, &whole), (Some(BITCOIN), &bitcoins)] {
        let mut read: Vec<ListedHeadline> = Vec::new();
        for _ in 0..expected.len() {
            let after = read.last().map(|one| one.id);
            read.extend(stored.newest(instrument, after, 1).await);
        }
        assert_eq!(&read, expected);
        let last = read.last().map(|one| one.id);
        assert_eq!(stored.newest(instrument, last, 50).await, []);
    }

    // A page of one instrument may go on after a headline that lacks its tag.
    let untagged = whole.iter().position(|one| one.instruments.is_empty());
    let untagged = untagged.unwrap();
    let after = stored
        .newest(Some(BITCOIN), Some(whole[untagged].id), 50)
        .await;
    let expected: Vec<_> = whole[untagged..]
        .iter()
        .filter(|one| !one.instruments.is_empty())
        .cloned()
        .collect();
    assert_eq!(after, expected);
}

#[tokio::test]
async fn nothing_follows_a_headline_there_is_not_and_an_instrument_without_headlines_has_none() {
    let stored = Stored::start().await;
    let headline = tagged("a", "economia/a/", NOW, &[BITCOIN]);
    stored.record(&[headline]).await;

    let unknown = Some(HeadlineId::generate());
    for instrument in [None, Some(BITCOIN)] {
        assert_eq!(stored.newest(instrument, unknown, 50).await, []);
    }
    assert_eq!(stored.newest(Some(ETHER), None, 50).await, []);
}

#[tokio::test]
async fn the_counts_are_of_each_instrument_tagged_after_the_time() {
    let stored = Stored::start().await;
    let after = NOW - Duration::DAY;
    stored
        .record(&[
            tagged("a", "economia/a/", NOW, &[BITCOIN, ETHER]),
            tagged("b", "economia/b/", after + Duration::SECOND, &[BITCOIN]),
            tagged("c", "economia/c/", after, &[BITCOIN, ETHER]),
            tagged("d", "economia/d/", NOW, &[]),
        ])
        .await;

    let counts = stored.api().tagged_counts(after).await.unwrap();
    assert_eq!(counts, HashMap::from([(BITCOIN, 2), (ETHER, 1)]));
    let none = stored.api().tagged_counts(NOW).await.unwrap();
    assert_eq!(none, HashMap::new());
}

#[tokio::test]
async fn every_method_answers_unavailable_when_its_pool_is_out_of_reach() {
    let store = HeadlineRepository::new(&pools(&out_of_reach(), &out_of_reach()));

    let (recorded, whole, of_one, counts) = tokio::join!(
        store.record(&[], NOW),
        store.newest(None, None, 50),
        store.newest(Some(BITCOIN), None, 50),
        store.tagged_counts(NOW),
    );

    for error in [
        recorded.unwrap_err(),
        whole.unwrap_err(),
        of_one.unwrap_err(),
        counts.unwrap_err(),
    ] {
        assert_eq!(error.code(), "NEWS_UNAVAILABLE");
    }
}
