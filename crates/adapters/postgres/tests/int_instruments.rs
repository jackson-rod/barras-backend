//! What markets keeps in Postgres, against a real one in a container of each test's own: the
//! catalog the migrations list, Bitstamp's 40 cryptos and the COLCAP's 22 stocks, and the five of
//! onboarding; the list in the order of the names, page after page, by class and by text, and from
//! the place of any instrument, a delisted one included; a delisted instrument neither listed nor
//! read; the tables' refusals; the pool each method takes; and every failure the one code of an
//! outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{DatabaseUrl, MarketsInstrumentRepository, Pools, migrate};
use barras_kernel::{AppError, Currency, InstrumentId, Page, PageLimit};
use barras_markets::domain::instrument::{Instrument, InstrumentFilter, SourcedInstrument};
use barras_markets::domain::instrument_class::InstrumentClass;
use barras_markets::domain::onboarding_code::OnboardingCode;
use barras_markets::domain::search_text::SearchText;
use barras_markets::domain::symbol::Symbol;
use barras_markets::ports::InstrumentStore;
use barras_testkit::{PostgresContainer, closed_port};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

struct Stored {
    container: PostgresContainer,
    instruments: MarketsInstrumentRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        Self {
            instruments: MarketsInstrumentRepository::new(&pools(&url, &url)),
            container,
        }
    }

    fn url(&self) -> DatabaseUrl {
        DatabaseUrl::parse(self.container.url()).unwrap()
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    /// The id of the instrument of a symbol, read by a statement that skips the repository.
    async fn id_of(&self, symbol: &str) -> InstrumentId {
        let id: Uuid = sqlx::query_scalar("SELECT id FROM barras.instruments WHERE symbol = $1")
            .bind(symbol)
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap();
        InstrumentId::from_uuid(id)
    }

    /// Every instrument, delisted ones included, with its class, in the order the database
    /// gives names and ids: its collation's, which no sort in Rust reproduces.
    async fn in_order(&self) -> Vec<(InstrumentId, String)> {
        let rows: Vec<(Uuid, String)> =
            sqlx::query_as("SELECT id, class FROM barras.instruments ORDER BY name, id")
                .fetch_all(&mut self.connect().await)
                .await
                .unwrap();
        rows.into_iter()
            .map(|(id, class)| (InstrumentId::from_uuid(id), class))
            .collect()
    }

    /// Delists the instrument of a symbol a day after it was listed.
    async fn delist(&self, symbol: &str) {
        sqlx::query(
            "UPDATE barras.instruments SET delisted_at = listed_at + interval '1 day' \
             WHERE symbol = $1",
        )
        .bind(symbol)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// Runs a statement; answers the SQLSTATE and the constraint of its refusal, or `None` when
    /// it passed.
    async fn refusal(&self, statement: &'static str) -> Option<(String, String)> {
        let ran = sqlx::query(statement)
            .execute(&mut self.connect().await)
            .await;
        let refused = ran.err()?;
        let refusal = refused.as_database_error().unwrap();
        Some((
            refusal.code().unwrap().into_owned(),
            refusal.constraint().unwrap().to_owned(),
        ))
    }

    async fn page(
        &self,
        filter: &InstrumentFilter,
        after: Option<InstrumentId>,
        limit: u32,
    ) -> Page<Instrument> {
        self.instruments
            .page(filter, after, PageLimit::new(limit).unwrap())
            .await
            .unwrap()
    }

    /// The symbols of the first page of a filter, up to 50.
    async fn symbols(&self, filter: &InstrumentFilter) -> Vec<String> {
        let page = self.page(filter, None, 50).await;
        page.items
            .into_iter()
            .map(|instrument| instrument.symbol.as_str().to_owned())
            .collect()
    }
}

fn pools(primary: &DatabaseUrl, read: &DatabaseUrl) -> Pools {
    Pools::new("barras-api", primary, read, NonZeroU32::new(4).unwrap())
}

/// A URL at which no database answers.
fn out_of_reach() -> DatabaseUrl {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    DatabaseUrl::parse(&url).unwrap()
}

fn every_class() -> InstrumentFilter {
    InstrumentFilter::default()
}

fn of_class(class: InstrumentClass) -> InstrumentFilter {
    InstrumentFilter {
        class: Some(class),
        text: None,
    }
}

fn finding(text: &str) -> InstrumentFilter {
    InstrumentFilter {
        class: None,
        text: Some(SearchText::new(text).unwrap()),
    }
}

fn ids(page: &Page<Instrument>) -> Vec<InstrumentId> {
    page.items.iter().map(|instrument| instrument.id).collect()
}

const UNAVAILABLE: &str = "MARKETS_UNAVAILABLE";

#[tokio::test]
async fn the_catalog_holds_bitstamp_s_40_cryptos_in_dollars_and_the_colcap_s_22_stocks_in_pesos() {
    let stored = Stored::start().await;

    let counts: Vec<(String, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT class, currency, source, count(*) FROM barras.instruments \
         GROUP BY class, currency, source ORDER BY class",
    )
    .fetch_all(&mut stored.connect().await)
    .await
    .unwrap();

    assert_eq!(
        counts,
        [
            ("crypto".into(), "USD".into(), Some("bitstamp".into()), 40),
            ("stocks".into(), "COP".into(), None, 22),
        ]
    );
}

#[tokio::test]
async fn each_crypto_of_onboarding_names_one_instrument() {
    let stored = Stored::start().await;

    let named: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT onboarding_code, symbol, class FROM barras.instruments \
         WHERE onboarding_code IS NOT NULL ORDER BY onboarding_code",
    )
    .fetch_all(&mut stored.connect().await)
    .await
    .unwrap();

    let expected = [
        ("btc", "BTC-USD"),
        ("eth", "ETH-USD"),
        ("sol", "SOL-USD"),
        ("usdc", "USDC-USD"),
        ("usdt", "USDT-USD"),
    ]
    .map(|(code, symbol)| (code.to_owned(), symbol.to_owned(), "crypto".to_owned()));
    assert_eq!(named, expected);
}

#[tokio::test]
async fn an_instrument_is_read_whole_and_an_id_of_none_is_no_instrument() {
    let stored = Stored::start().await;
    let (btc, geb) = (stored.id_of("BTC-USD").await, stored.id_of("GEB").await);

    let (bitcoin, energia, nothing) = tokio::join!(
        stored.instruments.listed(btc),
        stored.instruments.listed(geb),
        stored.instruments.listed(InstrumentId::generate()),
    );

    let bitcoin_whole = Instrument {
        id: btc,
        symbol: Symbol::new("BTC-USD").unwrap(),
        name: "Bitcoin".into(),
        class: InstrumentClass::Crypto,
        currency: Currency::USD,
        onboarding_code: Some(OnboardingCode::new("btc").unwrap()),
    };
    let energia_whole = Instrument {
        id: geb,
        symbol: Symbol::new("GEB").unwrap(),
        name: "Grupo Energía Bogotá".into(),
        class: InstrumentClass::Stocks,
        currency: Currency::new("COP").unwrap(),
        onboarding_code: None,
    };
    assert_eq!(bitcoin.unwrap(), Some(bitcoin_whole));
    assert_eq!(energia.unwrap(), Some(energia_whole));
    assert_eq!(nothing.unwrap(), None);
}

#[tokio::test]
async fn pages_of_seven_visit_every_instrument_once_in_the_order_of_names_then_ids() {
    let stored = Stored::start().await;
    let expected: Vec<InstrumentId> = stored
        .in_order()
        .await
        .into_iter()
        .map(|(id, _)| id)
        .collect();

    let (mut visited, mut sizes, mut after) = (Vec::new(), Vec::new(), None);
    loop {
        let page = stored.page(&every_class(), after, 7).await;
        visited.extend(ids(&page));
        sizes.push(page.items.len());
        match page.next {
            Some(cursor) => after = Some(InstrumentId::parse(cursor.as_str()).unwrap()),
            None => break,
        }
    }

    assert_eq!(visited.len(), 62);
    assert_eq!(visited, expected);
    assert_eq!(sizes, [7, 7, 7, 7, 7, 7, 7, 7, 6]);
}

#[tokio::test]
async fn the_class_keeps_the_instruments_of_its_class_alone() {
    let stored = Stored::start().await;
    let in_order = stored.in_order().await;
    let of = |class: &str| -> Vec<InstrumentId> {
        in_order
            .iter()
            .filter(|(_, its)| its == class)
            .map(|(id, _)| *id)
            .collect()
    };

    let (crypto, stock) = (
        of_class(InstrumentClass::Crypto),
        of_class(InstrumentClass::Stocks),
    );
    let (cryptos, stocks) = tokio::join!(
        stored.page(&crypto, None, 40),
        stored.page(&stock, None, 50),
    );

    assert_eq!(ids(&cryptos), of("crypto"));
    assert_eq!(ids(&stocks), of("stocks"));
    // Exactly 40 cryptos fill a page of 40, and none follows it.
    assert_eq!((cryptos.items.len(), cryptos.next), (40, None));
    assert_eq!((stocks.items.len(), stocks.next), (22, None));
}

#[tokio::test]
async fn the_text_is_found_in_the_name_or_the_symbol_in_any_case() {
    let stored = Stored::start().await;

    let bitcoin = ["BTC-USD", "BCH-USD"].map(String::from);
    assert_eq!(stored.symbols(&finding("bitcoin")).await, bitcoin);
    assert_eq!(stored.symbols(&finding("  BITCOIN ")).await, bitcoin);
    assert_eq!(stored.symbols(&finding("-usd")).await.len(), 40);
    assert_eq!(
        stored.symbols(&finding("grupo argos")).await,
        ["GRUPOARGOS", "PFGRUPOARG"].map(String::from)
    );
    assert_eq!(
        stored.symbols(&finding("Btcusd")).await,
        Vec::<String>::new()
    );

    let stocks_in_dollars = InstrumentFilter {
        class: Some(InstrumentClass::Stocks),
        text: Some(SearchText::new("-usd").unwrap()),
    };
    assert_eq!(
        stored.symbols(&stocks_in_dollars).await,
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn a_percent_sign_or_an_underscore_is_a_character_like_any_other() {
    let stored = Stored::start().await;

    assert_eq!(stored.symbols(&finding("%")).await, Vec::<String>::new());
    assert_eq!(stored.symbols(&finding("_")).await, Vec::<String>::new());
}

#[tokio::test]
async fn accents_are_not_folded() {
    let stored = Stored::start().await;

    assert_eq!(
        stored.symbols(&finding("energia")).await,
        Vec::<String>::new()
    );
    assert_eq!(
        stored.symbols(&finding("energía")).await,
        ["GEB"].map(String::from)
    );
}

#[tokio::test]
async fn after_a_delisted_instrument_the_list_goes_on_from_its_place() {
    let stored = Stored::start().await;
    let in_order = stored.in_order().await;
    let cardano = stored.id_of("ADA-USD").await;
    stored.delist("ADA-USD").await;

    let page = stored.page(&every_class(), Some(cardano), 3).await;

    let place = in_order.iter().position(|(id, _)| *id == cardano).unwrap();
    let following: Vec<InstrumentId> = in_order[place + 1..place + 4]
        .iter()
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(ids(&page), following);
}

#[tokio::test]
async fn an_instrument_of_another_class_is_a_place_the_filtered_list_goes_on_from() {
    let stored = Stored::start().await;
    let in_order = stored.in_order().await;
    let ecopetrol = stored.id_of("ECOPETROL").await;

    let page = stored
        .page(&of_class(InstrumentClass::Crypto), Some(ecopetrol), 50)
        .await;

    let place = in_order
        .iter()
        .position(|(id, _)| *id == ecopetrol)
        .unwrap();
    let following: Vec<InstrumentId> = in_order[place + 1..]
        .iter()
        .filter(|(_, class)| class == "crypto")
        .map(|(id, _)| *id)
        .collect();
    assert!(!following.is_empty());
    assert_eq!(ids(&page), following);
}

#[tokio::test]
async fn after_an_id_of_no_instrument_the_page_is_empty() {
    let stored = Stored::start().await;

    let page = stored
        .page(&every_class(), Some(InstrumentId::generate()), 50)
        .await;

    assert_eq!(
        page,
        Page {
            items: Vec::new(),
            next: None
        }
    );
}

#[tokio::test]
async fn a_delisted_instrument_is_neither_listed_nor_read() {
    let stored = Stored::start().await;
    let btc = stored.id_of("BTC-USD").await;
    stored.delist("BTC-USD").await;

    assert_eq!(stored.instruments.listed(btc).await.unwrap(), None);
    assert_eq!(
        stored.symbols(&finding("bitcoin")).await,
        ["BCH-USD"].map(String::from)
    );
    let cryptos = stored
        .page(&of_class(InstrumentClass::Crypto), None, 50)
        .await;
    assert_eq!(cryptos.items.len(), 39);
    assert!(!ids(&cryptos).contains(&btc));
}

#[tokio::test]
async fn a_source_s_listed_instruments_come_by_symbol_with_its_own_name_of_each() {
    let stored = Stored::start().await;
    stored.delist("ETH-USD").await;

    let sourced = stored.instruments.sourced("bitstamp").await.unwrap();

    let symbols: Vec<&str> = sourced.iter().map(|one| one.symbol.as_str()).collect();
    assert!(symbols.is_sorted(), "{symbols:?}");
    assert_eq!(symbols.len(), 39);
    assert!(!symbols.contains(&"ETH-USD"));
    let bitcoin = SourcedInstrument {
        id: stored.id_of("BTC-USD").await,
        symbol: Symbol::new("BTC-USD").unwrap(),
        currency: Currency::USD,
        pair: "btcusd".into(),
    };
    assert!(sourced.contains(&bitcoin));
    assert_eq!(stored.instruments.sourced("another").await.unwrap(), []);
}

#[tokio::test]
async fn the_tables_refuse_what_breaks_their_rules() {
    let stored = Stored::start().await;
    let check = |constraint: &str| Some(("23514".to_owned(), constraint.to_owned()));

    // A stock with no source and an alias of its own: the rows every refusal below breaks once.
    let stock = stored
        .refusal(
            "INSERT INTO barras.instruments (id, symbol, name, class, currency, listed_at) \
             VALUES ('01a295e5-e000-7000-8000-00000000f001', 'NEW.CO', 'New Co', 'stocks', 'COP', \
             '2026-12-21 00:00:00+00')",
        )
        .await;
    let alias = stored
        .refusal(
            "INSERT INTO barras.instrument_aliases (instrument_id, alias) \
             VALUES ('01a295e5-e000-7000-8000-00000000f001', 'new co 2')",
        )
        .await;
    assert_eq!((stock, alias), (None, None));

    let refusals = [
        stored
            .refusal(
                "INSERT INTO barras.instruments (id, symbol, name, class, currency, listed_at) \
                 VALUES ('01a295e5-e000-7000-8000-00000000f002', 'new.co2', 'New Co', 'stocks', \
                 'COP', '2026-12-21 00:00:00+00')",
            )
            .await,
        stored
            .refusal(
                "INSERT INTO barras.instruments \
                 (id, symbol, name, class, currency, source, listed_at) \
                 VALUES ('01a295e5-e000-7000-8000-00000000f003', 'NEW.CO3', 'New Co', 'stocks', \
                 'COP', 'bitstamp', '2026-12-21 00:00:00+00')",
            )
            .await,
        stored
            .refusal(
                "INSERT INTO barras.instruments (id, symbol, name, class, currency, listed_at) \
                 VALUES ('01a295e5-e000-7000-8000-00000000f004', 'NEW-USD', 'New', 'crypto', \
                 'USD', '2026-12-21 00:00:00+00')",
            )
            .await,
        stored
            .refusal(
                "INSERT INTO barras.instruments \
                 (id, symbol, name, class, currency, source, source_symbol, onboarding_code, \
                 listed_at) \
                 VALUES ('01a295e5-e000-7000-8000-00000000f005', 'NEW-USD', 'New', 'crypto', \
                 'USD', 'bitstamp', 'newusd', 'doge', '2026-12-21 00:00:00+00')",
            )
            .await,
        stored
            .refusal(
                "INSERT INTO barras.instruments \
                 (id, symbol, name, class, currency, listed_at, delisted_at) \
                 VALUES ('01a295e5-e000-7000-8000-00000000f006', 'NEW.CO6', 'New Co', 'stocks', \
                 'COP', '2026-12-21 00:00:00+00', '2026-12-21 00:00:00+00')",
            )
            .await,
        stored
            .refusal(
                "INSERT INTO barras.instrument_aliases (instrument_id, alias) \
                 VALUES ('01a295e5-e000-7000-8000-00000000f001', 'energía')",
            )
            .await,
        stored
            .refusal(
                "INSERT INTO barras.instrument_aliases (instrument_id, alias) \
                 VALUES ('01a295e5-e000-7000-8000-00000000f001', 'new  co')",
            )
            .await,
    ];

    assert_eq!(
        refusals,
        [
            check("instruments_symbol_check"),
            check("instruments_source_pair_check"),
            check("instruments_crypto_source_check"),
            check("instruments_onboarding_code_check"),
            check("instruments_delisted_after_listed_check"),
            check("instrument_aliases_alias_check"),
            check("instrument_aliases_alias_check"),
        ]
    );
}

#[tokio::test]
async fn a_row_that_does_not_read_back_is_an_outage() {
    let stored = Stored::start().await;
    sqlx::query("ALTER TABLE barras.instruments DROP CONSTRAINT instruments_symbol_check")
        .execute(&mut stored.connect().await)
        .await
        .unwrap();
    let inserted = stored
        .refusal(
            "INSERT INTO barras.instruments (id, symbol, name, class, currency, listed_at) \
             VALUES ('01a295e5-e000-7000-8000-00000000f007', 'zzz.bad', 'Bad Row', 'stocks', \
             'COP', '2026-12-21 00:00:00+00')",
        )
        .await;
    assert_eq!(inserted, None);
    let bad = InstrumentId::parse("01a295e5-e000-7000-8000-00000000f007").unwrap();

    let its_symbol = finding("zzz.bad");
    let (listed, page) = tokio::join!(
        stored.instruments.listed(bad),
        stored
            .instruments
            .page(&its_symbol, None, PageLimit::new(50).unwrap()),
    );

    let codes = [listed.unwrap_err().code(), page.unwrap_err().code()];
    assert_eq!(codes, [UNAVAILABLE; 2]);
}

#[tokio::test]
async fn the_catalog_is_read_on_the_read_pool() {
    let stored = Stored::start().await;
    let btc = stored.id_of("BTC-USD").await;
    let (limit, its_symbol, every) = (
        PageLimit::new(1).unwrap(),
        finding("BTC-USD"),
        every_class(),
    );

    let read_alone = MarketsInstrumentRepository::new(&pools(&out_of_reach(), &stored.url()));
    let (listed, page, sourced) = tokio::join!(
        read_alone.listed(btc),
        read_alone.page(&its_symbol, None, limit),
        read_alone.sourced("bitstamp"),
    );
    assert_eq!(sourced.unwrap().len(), 40);
    assert_eq!(listed.unwrap().map(|instrument| instrument.id), Some(btc));
    assert_eq!(ids(&page.unwrap()), [btc]);

    let primary_alone = MarketsInstrumentRepository::new(&pools(&stored.url(), &out_of_reach()));
    let (listed, page) = tokio::join!(
        primary_alone.listed(btc),
        primary_alone.page(&every, None, limit),
    );
    let codes = [listed.unwrap_err().code(), page.unwrap_err().code()];
    assert_eq!(codes, [UNAVAILABLE; 2]);
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage_for_every_method() {
    let url = out_of_reach();
    let instruments = MarketsInstrumentRepository::new(&pools(&url, &url));
    let every = every_class();

    let (listed, page, sourced) = tokio::join!(
        instruments.listed(InstrumentId::generate()),
        instruments.page(&every, None, PageLimit::new(20).unwrap()),
        instruments.sourced("bitstamp"),
    );

    let codes = [
        listed.unwrap_err().code(),
        page.unwrap_err().code(),
        sourced.unwrap_err().code(),
    ];
    assert_eq!(codes, [UNAVAILABLE; 3]);
}
