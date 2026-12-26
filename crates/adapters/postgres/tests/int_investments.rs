//! A person's investments and their movements in Postgres, against a real one in a container of
//! each test's own: each write deciding inside its transaction as the domain does, on what it
//! locked, so that two sales never spend one holding and no archived investment holds anything;
//! the limits of 50 and of 5,000 held under their locks; every figure read back as it was stored,
//! at the edges of what a number may be too; the page of movements, newest first, each of them
//! once; the CHECKs, equal to the rules of the domain's types; the rows gone with their person;
//! and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{CapitalInvestmentRepository, DatabaseUrl, Pools, migrate};
use barras_capital::domain::amount::Amount;
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::claim::Made;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::holding;
use barras_capital::domain::investment::{
    Investment, InvestmentChange, InvestmentId, NewInvestment,
};
use barras_capital::domain::linking::{LinkRequest, ListedInstrument};
use barras_capital::domain::movement::{Movement, MovementFigures, MovementId};
use barras_capital::domain::movement_key::MovementKey;
use barras_capital::domain::movement_kind::MovementKind;
use barras_capital::domain::name::Name;
use barras_capital::domain::place::Kept;
use barras_capital::domain::quantity::{HeldQuantity, Quantity, UnitPrice};
use barras_capital::ports::InvestmentStore;
use barras_capital::testing::{investment_attempt, movement_attempt};
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{
    AppError, Currency, Cursor, Institution, InstrumentId, Page, PageLimit, UserId, round_money,
};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::{Duration, OffsetDateTime, UtcOffset};
use uuid::Uuid;

struct Stored {
    container: PostgresContainer,
    investments: CapitalInvestmentRepository,
}

/// Opens the investment under an id of its own.
async fn open(
    investments: &CapitalInvestmentRepository,
    user: UserId,
    new: NewInvestment,
    at: OffsetDateTime,
) -> Result<Investment, CapitalError> {
    let made = investments.create(user, investment_attempt(new), at).await;
    made.map(Made::into_record)
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
        Self {
            investments: CapitalInvestmentRepository::new(&pools),
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    /// A person with nothing else: no identity, consent or session, whose rows would keep them
    /// from being deleted.
    async fn user(&self, n: u128) -> UserId {
        let id = Uuid::from_u128(0x0190_0000_0000_7000_8000_0000_0000_0000 + n);
        sqlx::query(
            "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ($1, $2, 'trader', now())",
        )
        .bind(id)
        .bind(format!("person{n}@example.com"))
        .execute(&mut self.connect().await)
        .await
        .unwrap();
        UserId::from_uuid(id)
    }

    /// An investment of `user` with no movement, created at `at(0)`.
    async fn open(&self, user: UserId, class: AssetClass) -> Investment {
        open(&self.investments, user, opening(class), at(0))
            .await
            .unwrap()
    }

    /// An investment of `user` that holds `quantity`, bought in one movement at `at(0)`.
    async fn holding(&self, user: UserId, quantity: &str) -> Investment {
        let opened = self.open(user, AssetClass::Crypto).await;
        self.record(user, &opened, buy(0, quantity, "10")).await
    }

    /// Records `movement`, which must pass, and answers the investment after it.
    async fn record(
        &self,
        user: UserId,
        investment: &Investment,
        movement: Movement,
    ) -> Investment {
        self.investments
            .record(
                user,
                investment.id,
                movement_attempt(investment.id, movement, None),
                None,
                at(0),
            )
            .await
            .unwrap()
            .into_record()
            .investment
    }

    /// `count` investments of `user` with no movement, written by one statement that skips the
    /// repository.
    async fn investments_of(&self, user: UserId, count: i32) {
        sqlx::query(
            "INSERT INTO barras.investments \
                 (id, user_id, name, class, institution, currency, quantity, value, \
                  created_at, updated_at) \
             SELECT uuidv7(), $1, 'Inversión ' || n, 'crypto', 'binance', 'COP', 0, 0, \
                    now(), now() \
             FROM generate_series(1, $2) AS n",
        )
        .bind(user.as_uuid())
        .bind(count)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// `count` buys of one unit at 10, a minute apart from `at(0)` on, written by one statement
    /// that skips the repository. It leaves the investment's figures as they were, which every
    /// record and deletion recomputes from the movements alone.
    async fn buys_of(&self, user: UserId, investment: &Investment, count: i32) {
        sqlx::query(
            "INSERT INTO barras.investment_movements \
                 (id, investment_id, user_id, kind, occurred_at, quantity, unit_price, created_at) \
             SELECT uuidv7(), $1, $2, 'buy', $3 + (n - 1) * interval '1 minute', 1, 10, now() \
             FROM generate_series(1, $4) AS n",
        )
        .bind(investment.id.as_uuid())
        .bind(user.as_uuid())
        .bind(at(0))
        .bind(count)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// How many investments `user` has, archived ones included.
    async fn investment_rows(&self, user: UserId) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM barras.investments WHERE user_id = $1")
            .bind(user.as_uuid())
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// How many movements are stored, whoever's they are.
    async fn movement_rows(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM barras.investment_movements")
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// Whether the investment is archived, and the quantity its row holds.
    async fn archived_with(&self, id: InvestmentId) -> (bool, Decimal) {
        sqlx::query_as(
            "SELECT archived_at IS NOT NULL, quantity FROM barras.investments WHERE id = $1",
        )
        .bind(id.as_uuid())
        .fetch_one(&mut self.connect().await)
        .await
        .unwrap()
    }

    /// The person's one active investment and the first page of its movements, as they are read.
    async fn read(&self, user: UserId) -> (Investment, Vec<Movement>) {
        let [investment] = self
            .investments
            .list(user)
            .await
            .unwrap()
            .try_into()
            .expect("the person has one active investment");
        let page = self.page(user, investment.id, 50, None).await.unwrap();
        (investment, page.items)
    }

    async fn page(
        &self,
        user: UserId,
        id: InvestmentId,
        limit: u32,
        after: Option<&Cursor>,
    ) -> Result<Page<Movement>, CapitalError> {
        let after = after.map(|cursor| MovementKey::decode(cursor.as_str()).unwrap());
        self.investments
            .movements(user, id, PageLimit::new(limit).unwrap(), after)
            .await
    }

    /// A transaction of its own that has run `lock` and holds what it took until `release`, so
    /// that the writes started meanwhile meet at it.
    async fn locked_by(&self, lock: &'static str, key: Uuid) -> PgConnection {
        let mut holder = self.connect().await;
        sqlx::raw_sql("BEGIN").execute(&mut holder).await.unwrap();
        sqlx::query(lock)
            .bind(key)
            .execute(&mut holder)
            .await
            .unwrap();
        holder
    }

    async fn row_locked(&self, id: InvestmentId) -> PgConnection {
        self.locked_by(
            "SELECT 1 FROM barras.investments WHERE id = $1 FOR UPDATE",
            id.as_uuid(),
        )
        .await
    }

    /// Returns once `sessions` sessions of the database wait for a lock, polled from a connection
    /// of its own, which sees each poll afresh.
    async fn waiting_for_a_lock(&self, sessions: i64) {
        let mut watcher = self.connect().await;
        let mut waiting = 0;
        for _ in 0..500 {
            waiting = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .fetch_one(&mut watcher)
            .await
            .unwrap();
            if waiting == sessions {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(waiting, sessions, "the sessions waiting for a lock");
    }

    /// Writes an investment of `user` with `columns`, skipping the repository; answers the
    /// SQLSTATE and the constraint of its refusal, or `None` when it passed.
    async fn insert_investment(
        &self,
        user: UserId,
        columns: InvestmentColumns,
    ) -> Option<(String, String)> {
        // The figures go as text, so that nothing on this side rounds what a CHECK must refuse.
        let written = sqlx::query(
            "INSERT INTO barras.investments \
                 (id, user_id, name, class, institution, currency, quantity, last_price, value, \
                  created_at, updated_at) \
             VALUES (uuidv7(), $1, 'Bitcoin', $2, 'binance', $3, $4::text::numeric, \
                     $5::text::numeric, $6::text::numeric, now(), now())",
        )
        .bind(user.as_uuid())
        .bind(columns.class)
        .bind(columns.currency)
        .bind(columns.quantity)
        .bind(columns.last_price)
        .bind(columns.value)
        .execute(&mut self.connect().await)
        .await;
        refusal(written.err()?)
    }

    /// Writes a movement with `columns`, as `insert_investment` writes an investment.
    async fn insert_movement(
        &self,
        user: UserId,
        investment: &Investment,
        columns: MovementColumns,
    ) -> Option<(String, String)> {
        let written = sqlx::query(
            "INSERT INTO barras.investment_movements \
                 (id, investment_id, user_id, kind, occurred_at, quantity, unit_price, amount, \
                  created_at) \
             VALUES (uuidv7(), $1, $2, $3, $4::text::timestamptz, $5::text::numeric, \
                     $6::text::numeric, $7::text::numeric, now())",
        )
        .bind(investment.id.as_uuid())
        .bind(user.as_uuid())
        .bind(columns.kind)
        .bind(columns.occurred_at)
        .bind(columns.quantity)
        .bind(columns.unit_price)
        .bind(columns.amount)
        .execute(&mut self.connect().await)
        .await;
        refusal(written.err()?)
    }
}

/// An investment's columns as a write that skips the repository gives them: one that holds
/// nothing, unless a test changes one.
struct InvestmentColumns {
    class: &'static str,
    currency: &'static str,
    quantity: &'static str,
    last_price: Option<&'static str>,
    value: &'static str,
}

impl Default for InvestmentColumns {
    fn default() -> Self {
        Self {
            class: "crypto",
            currency: "COP",
            quantity: "0",
            last_price: None,
            value: "0",
        }
    }
}

/// A movement's columns, for the same: a buy of one unit at 10, unless a test changes one.
#[derive(Clone, Copy)]
struct MovementColumns {
    kind: &'static str,
    occurred_at: &'static str,
    quantity: Option<&'static str>,
    unit_price: Option<&'static str>,
    amount: Option<&'static str>,
}

impl Default for MovementColumns {
    fn default() -> Self {
        Self {
            kind: "buy",
            occurred_at: "2026-12-01 12:00:00-05",
            quantity: Some("1"),
            unit_price: Some("10"),
            amount: None,
        }
    }
}

/// The SQLSTATE and the constraint of a statement's refusal.
fn refusal(refused: sqlx::Error) -> Option<(String, String)> {
    let refusal = refused.as_database_error().unwrap();
    Some((
        refusal.code().unwrap().into_owned(),
        refusal.constraint().unwrap().to_owned(),
    ))
}

fn refused_by(constraint: &str) -> Option<(String, String)> {
    Some(("23514".to_owned(), constraint.to_owned()))
}

/// A time `minutes` after a fixed one, in whole seconds, which Postgres keeps exactly.
fn at(minutes: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap() + Duration::minutes(minutes)
}

fn decimal(text: &str) -> Decimal {
    Decimal::from_str_exact(text).unwrap()
}

/// A new investment of `class`, in pesos.
fn opening(class: AssetClass) -> NewInvestment {
    NewInvestment {
        id: InvestmentId::generate(),
        name: Name::parse("Bitcoin").unwrap(),
        class,
        institution: Institution::Binance,
        currency: Currency::COP,
        instrument: None,
    }
}

/// A request to follow `id`, which the catalog lists as `listed`, or no longer lists.
fn link(id: InstrumentId, listed: Option<(AssetClass, Currency)>) -> Option<LinkRequest> {
    Some(LinkRequest {
        id,
        listed: listed.map(|(class, currency)| ListedInstrument { class, currency }),
    })
}

/// A change of the name alone, which follows `instrument`.
fn renamed(instrument: Option<LinkRequest>) -> InvestmentChange {
    InvestmentChange {
        name: Name::parse("Bitcoin frío").unwrap(),
        institution: Institution::Binance,
        instrument,
    }
}

fn movement(kind: MovementKind, occurred_at: OffsetDateTime, figures: MovementFigures) -> Movement {
    Movement::new(MovementId::generate(), kind, occurred_at, figures).unwrap()
}

fn trade(kind: MovementKind, minutes: i64, quantity: &str, unit_price: &str) -> Movement {
    let figures = MovementFigures::Trade {
        quantity: Quantity::parse(quantity).unwrap(),
        unit_price: UnitPrice::parse(unit_price).unwrap(),
    };
    movement(kind, at(minutes), figures)
}

fn buy(minutes: i64, quantity: &str, unit_price: &str) -> Movement {
    trade(MovementKind::Buy, minutes, quantity, unit_price)
}

fn sell(minutes: i64, quantity: &str) -> Movement {
    trade(MovementKind::Sell, minutes, quantity, "10")
}

fn price_update(minutes: i64, unit_price: &str) -> Movement {
    let unit_price = UnitPrice::parse(unit_price).unwrap();
    movement(
        MovementKind::PriceUpdate,
        at(minutes),
        MovementFigures::Price { unit_price },
    )
}

fn cash(kind: MovementKind, minutes: i64, amount: &str) -> Movement {
    let amount = Amount::new(decimal(amount)).unwrap();
    movement(kind, at(minutes), MovementFigures::Cash { amount })
}

/// The price update at `minutes` under the id `n`, for the order of movements at one instant.
fn price_update_of(n: u128, minutes: i64) -> Movement {
    let unit_price = UnitPrice::parse("10").unwrap();
    Movement::new(
        MovementId::from_uuid(Uuid::from_u128(
            0x0191_0000_0000_7000_8000_0000_0000_0000 + n,
        )),
        MovementKind::PriceUpdate,
        at(minutes),
        MovementFigures::Price { unit_price },
    )
    .unwrap()
}

/// The investment's figures, as text.
fn figures(investment: &Investment) -> (String, Option<String>, String) {
    (
        investment.quantity.decimal().to_string(),
        investment
            .last_price
            .map(|price| price.decimal().to_string()),
        investment.value.amount().to_string(),
    )
}

fn expected(
    quantity: &str,
    last_price: Option<&str>,
    value: &str,
) -> (String, Option<String>, String) {
    (
        quantity.to_owned(),
        last_price.map(str::to_owned),
        value.to_owned(),
    )
}

/// The movement's quantity, unit price and amount, as text.
fn carried(movement: &Movement) -> [Option<String>; 3] {
    let text = |number: Decimal| Some(number.to_string());
    match movement.figures() {
        MovementFigures::Trade {
            quantity,
            unit_price,
        } => [text(quantity.decimal()), text(unit_price.decimal()), None],
        MovementFigures::Price { unit_price } => [None, text(unit_price.decimal()), None],
        MovementFigures::Cash { amount } => [None, None, text(amount.amount())],
    }
}

/// `1.5` equals `1.50` as a `Decimal`, and an instant equals itself at another offset: so a test
/// that an answer is what the next read gives compares what each says as text too.
fn assert_same_investment(answered: &Investment, read: &Investment) {
    assert_eq!(answered, read);
    assert_eq!(figures(answered), figures(read));
    for (answered, read) in [
        (answered.created_at, read.created_at),
        (answered.updated_at, read.updated_at),
    ] {
        assert_eq!(answered.to_string(), read.to_string());
    }
}

fn assert_same_movement(answered: &Movement, read: &Movement) {
    assert_eq!(answered, read);
    assert_eq!(carried(answered), carried(read));
    assert_eq!(
        answered.occurred_at().to_string(),
        read.occurred_at().to_string()
    );
}

#[tokio::test]
async fn an_investment_is_created_with_no_figures_and_the_next_list_reads_the_answer() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let new = opening(AssetClass::Stocks);
    // A clock that says nanoseconds, at an offset of its own: Postgres keeps neither.
    let clock = at(0) + Duration::nanoseconds(123_456_789);
    let clock = clock.to_offset(UtcOffset::from_hms(-5, 0, 0).unwrap());

    let created = open(&stored.investments, user, new.clone(), clock)
        .await
        .unwrap();

    let (read, movements) = stored.read(user).await;
    assert_same_investment(&created, &read);
    assert_eq!(movements, []);
    assert_eq!(created.id, new.id);
    assert_eq!(created.class, AssetClass::Stocks);
    assert_eq!(created.institution, Institution::Binance);
    assert_eq!(created.currency, Currency::COP);
    assert_eq!(created.last_price, None);
    assert_eq!(figures(&created), expected("0", None, "0.00"));
    assert_eq!(
        created.created_at.to_string(),
        "2027-01-15 8:00:00.123456 +00:00:00"
    );
    assert_eq!(created.updated_at, created.created_at);
}

#[tokio::test]
async fn a_list_gives_the_person_s_own_active_ones_oldest_first_then_by_id() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    let mut twins = [opening(AssetClass::Crypto), opening(AssetClass::Bank)];
    twins.sort_by_key(|new| new.id.as_uuid());
    let [first, second] = twins;
    let store = &stored.investments;
    // Written against both orders: the newest first, and of the two at one time the later id.
    let newest = open(store, user, opening(AssetClass::Stocks), at(2)).await;
    let second = open(store, user, second, at(1)).await;
    let first = open(store, user, first, at(1)).await;
    let archived = open(store, user, opening(AssetClass::Crypto), at(0)).await;
    store
        .archive(user, archived.unwrap().id, at(3))
        .await
        .unwrap();
    let theirs = open(store, other, opening(AssetClass::Crypto), at(0)).await;

    let listed = store.list(user).await.unwrap();

    assert_eq!(listed, [first, second, newest].map(Result::unwrap));
    assert_eq!(store.list(other).await.unwrap(), [theirs.unwrap()]);
}

#[tokio::test]
async fn an_update_changes_the_name_and_the_institution_alone() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let before = stored.holding(user, "2").await;
    let change = InvestmentChange {
        name: Name::parse("Bitcoin frío").unwrap(),
        institution: Institution::Other,
        instrument: None,
    };

    let updated = stored
        .investments
        .update(user, before.id, change.clone(), at(9))
        .await
        .unwrap();

    assert_eq!(updated, before.changed(change, at(9)).unwrap());
    assert_same_investment(&updated, &stored.read(user).await.0);
    assert_eq!(figures(&updated), expected("2", Some("10"), "20.00"));
}

#[tokio::test]
async fn the_instrument_an_investment_follows_is_stored_and_read_back() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let bitcoin = InstrumentId::generate();
    let new = NewInvestment {
        instrument: Some(bitcoin),
        ..opening(AssetClass::Crypto)
    };

    let created = open(&stored.investments, user, new, at(0)).await.unwrap();

    assert_eq!(created.instrument, Some(bitcoin));
    assert_same_investment(&created, &stored.read(user).await.0);
}

#[tokio::test]
async fn an_update_keeps_a_link_the_catalog_no_longer_lists_and_unlinks_with_none() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let store = &stored.investments;
    let before = stored.holding(user, "2").await;
    let bitcoin = InstrumentId::generate();
    let listed = Some((AssetClass::Crypto, Currency::COP));
    let linked = store.update(user, before.id, renamed(link(bitcoin, listed)), at(1));
    assert_eq!(linked.await.unwrap().instrument, Some(bitcoin));

    // The catalog no longer lists it: the stored link is decided on the locked row, and kept.
    let delisted = renamed(link(bitcoin, None));
    let kept = store
        .update(user, before.id, delisted, at(2))
        .await
        .unwrap();
    assert_eq!(kept.instrument, Some(bitcoin));
    assert_same_investment(&kept, &stored.read(user).await.0);

    let unlinked = store.update(user, before.id, renamed(None), at(3)).await;
    let unlinked = unlinked.unwrap();
    assert_eq!(unlinked.instrument, None);
    assert_same_investment(&unlinked, &stored.read(user).await.0);
    assert_eq!(figures(&unlinked), expected("2", Some("10"), "20.00"));
}

#[tokio::test]
async fn an_update_whose_link_does_not_hold_changes_nothing() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let store = &stored.investments;
    let held = stored.holding(user, "2").await;
    let bitcoin = InstrumentId::generate();
    let listed = Some((AssetClass::Crypto, Currency::COP));
    store
        .update(user, held.id, renamed(link(bitcoin, listed)), at(1))
        .await
        .unwrap();
    let before = stored.read(user).await;

    let refused = [
        link(InstrumentId::generate(), None),
        link(
            InstrumentId::generate(),
            Some((AssetClass::Crypto, Currency::USD)),
        ),
        link(
            InstrumentId::generate(),
            Some((AssetClass::Stocks, Currency::COP)),
        ),
    ]
    .map(|instrument| store.update(user, held.id, renamed(instrument), at(5)));

    for update in refused {
        assert_eq!(update.await.unwrap_err().code(), "INSTRUMENT_NOT_LINKABLE");
    }
    assert_eq!(stored.read(user).await, before);
    assert_eq!(before.0.instrument, Some(bitcoin));
}

#[tokio::test]
async fn every_kind_is_recorded_and_the_next_list_and_page_read_the_answer() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let store = &stored.investments;
    let offset = UtcOffset::from_hms(-5, 0, 0).unwrap();
    let recorded = [
        (
            AssetClass::Stocks,
            buy(0, "1.5", "2000.25"),
            expected("1.5", Some("2000.25"), "3000.38"),
        ),
        (
            AssetClass::Stocks,
            sell(1, "0.5"),
            expected("1", Some("10"), "10.00"),
        ),
        (
            AssetClass::Stocks,
            price_update(2, "0"),
            expected("1", Some("0"), "0.00"),
        ),
        (
            AssetClass::Stocks,
            cash(MovementKind::Dividend, 3, "35"),
            expected("1", Some("0"), "0.00"),
        ),
        (
            AssetClass::Bank,
            cash(MovementKind::Deposit, 0, "1000000.5"),
            expected("1000000.5", Some("1"), "1000000.50"),
        ),
        (
            AssetClass::Bank,
            cash(MovementKind::Withdrawal, 1, "0.5"),
            expected("1000000", Some("1"), "1000000.00"),
        ),
        (
            AssetClass::Bank,
            cash(MovementKind::Interest, 2, "0.01"),
            expected("1000000.01", Some("1"), "1000000.01"),
        ),
    ];

    for class in [AssetClass::Stocks, AssetClass::Bank] {
        let opened = stored.open(user, class).await;
        for (_, movement, after) in recorded.iter().filter(|(of, ..)| *of == class) {
            let kind = movement.kind().code();
            // The instants as no clock of ours gives them, past the microsecond and off UTC: the
            // answer is what the row kept all the same.
            let instant = movement.occurred_at() + Duration::nanoseconds(654_321_987);
            let sent = Movement::new(
                movement.id(),
                movement.kind(),
                instant.to_offset(offset),
                movement.figures(),
            );
            let clock = (at(60) + Duration::nanoseconds(123_456_789)).to_offset(offset);

            let answer = store
                .record(
                    user,
                    opened.id,
                    movement_attempt(opened.id, sent.unwrap(), None),
                    None,
                    clock,
                )
                .await
                .unwrap()
                .into_record();

            let (investment, movements) = stored.read(user).await;
            assert_same_investment(&answer.investment, &investment);
            assert_same_movement(&answer.movement, movements.first().unwrap());
            assert_eq!(answer.movement.id(), movement.id(), "{kind}");
            assert_eq!(answer.movement.kind(), movement.kind(), "{kind}");
            assert_eq!(carried(&answer.movement), carried(movement), "{kind}");
            assert_eq!(answer.movement.occurred_at().offset(), UtcOffset::UTC);
            assert_eq!(answer.movement.occurred_at().nanosecond(), 654_321_000);
            assert_eq!(answer.investment.updated_at.offset(), UtcOffset::UTC);
            assert_eq!(answer.investment.updated_at.nanosecond(), 123_456_000);
            assert_eq!(answer.investment.created_at, opened.created_at);
            assert_eq!(&figures(&answer.investment), after, "{kind}");
        }
        // Emptied by hand, since neither class gives a way to leave the list while it holds
        // something.
        sqlx::query(
            "UPDATE barras.investments SET quantity = 0, archived_at = now() WHERE id = $1",
        )
        .bind(opened.id.as_uuid())
        .execute(&mut stored.connect().await)
        .await
        .unwrap();
    }
}

/// At most 18 digits on each side of the point and 28 in all: what a `Decimal` holds for certain,
/// and what sqlx's decoder must give back digit for digit.
#[tokio::test]
async fn the_longest_numbers_are_stored_and_read_back_digit_for_digit() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let opened = stored.open(user, AssetClass::Crypto).await;
    let longest = [
        "123456789012345678.1234567891",
        "999999999999999999.9999999999",
        "1234567890.123456789012345678",
        "9999999999.999999999999999999",
        "0.000000000000000001",
        "123456789012345679",
        "0.123456789012345678",
    ];

    for number in longest {
        let smallest = "0.000000000000000001";
        // As a price before anything is held, and as a quantity bought and sold again.
        let priced = stored.record(user, &opened, price_update(0, number)).await;
        let bought = buy(1, number, smallest);
        let held = stored.record(user, &opened, bought).await;
        let (read, movements) = stored.read(user).await;

        assert_eq!(figures(&priced).1.as_deref(), Some(number));
        assert_eq!(figures(&held).0, number);
        assert_same_investment(&held, &read);
        let [quantity, unit_price, _] = carried(movements.first().unwrap());
        assert_eq!(quantity.as_deref(), Some(number));
        assert_eq!(unit_price.as_deref(), Some(smallest));
        let columns: (String, String) = sqlx::query_as(
            "SELECT trim_scale(m.quantity)::text, trim_scale(i.quantity)::text \
             FROM barras.investment_movements m \
             JOIN barras.investments i ON i.id = m.investment_id \
             WHERE m.id = $1",
        )
        .bind(bought.id().as_uuid())
        .fetch_one(&mut stored.connect().await)
        .await
        .unwrap();
        assert_eq!(columns, (number.to_owned(), number.to_owned()));
        for movement in movements {
            stored
                .investments
                .delete(user, opened.id, movement.id(), at(2))
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn a_deletion_recomputes_the_figures_from_the_rest() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let held = stored.holding(user, "2").await;
    let mistaken = buy(1, "3", "50");
    stored.record(user, &held, mistaken).await;

    let after = stored
        .investments
        .delete(user, held.id, mistaken.id(), at(9))
        .await
        .unwrap()
        .investment;

    let (read, movements) = stored.read(user).await;
    assert_same_investment(&after, &read);
    assert_eq!(figures(&after), expected("2", Some("10"), "20.00"));
    assert_eq!(after.updated_at, at(9));
    assert_eq!(movements.len(), 1);

    let emptied = stored
        .investments
        .delete(user, held.id, movements[0].id(), at(10))
        .await
        .unwrap()
        .investment;

    assert_eq!(figures(&emptied), expected("0", None, "0.00"));
    assert_same_investment(&emptied, &stored.read(user).await.0);
}

#[tokio::test]
async fn a_refused_write_changes_nothing() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let store = &stored.investments;
    let held = stored.holding(user, "2").await;
    let sold = sell(1, "2");
    stored.record(user, &held, sold).await;
    stored.record(user, &held, buy(2, "1", "10")).await;
    let before = stored.read(user).await;
    let bought = before.1.last().unwrap().id();
    let unknown = MovementId::generate();
    // Another investment's movement, which this one must not find.
    let other = stored.user(2).await;
    let theirs = stored.holding(other, "5").await;
    let theirs_bought = stored.read(other).await.1[0].id();

    let refused = [
        store
            .record(
                user,
                held.id,
                movement_attempt(held.id, sell(3, "2"), None),
                None,
                at(9),
            )
            .await
            .err(),
        // Dated between the sale and the buy that followed it.
        store
            .record(
                user,
                held.id,
                movement_attempt(held.id, sell(1, "1"), None),
                None,
                at(9),
            )
            .await
            .err(),
        store
            .record(
                user,
                held.id,
                movement_attempt(held.id, buy(3, "999999999999999999", "0"), None),
                None,
                at(9),
            )
            .await
            .err(),
        store
            .record(
                user,
                held.id,
                movement_attempt(held.id, cash(MovementKind::Deposit, 3, "1"), None),
                None,
                at(9),
            )
            .await
            .err(),
        store.delete(user, held.id, bought, at(9)).await.err(),
        store.delete(user, held.id, unknown, at(9)).await.err(),
        store
            .delete(user, held.id, theirs_bought, at(9))
            .await
            .err(),
        store.archive(user, held.id, at(9)).await.err(),
    ];

    assert_eq!(
        refused.map(|error| error.unwrap().code()),
        [
            "HOLDING_WOULD_BE_NEGATIVE",
            "HOLDING_WOULD_BE_NEGATIVE",
            "HOLDING_OUT_OF_RANGE",
            "MOVEMENT_KIND_NOT_ALLOWED",
            "HOLDING_WOULD_BE_NEGATIVE",
            "MOVEMENT_NOT_FOUND",
            "MOVEMENT_NOT_FOUND",
            "INVESTMENT_NOT_EMPTY",
        ]
    );
    assert_eq!(stored.read(user).await, before);
    assert_eq!(stored.read(other).await.0, theirs);
    assert_eq!(stored.archived_with(held.id).await, (false, Decimal::ONE));
}

#[tokio::test]
async fn another_person_s_investment_an_archived_one_and_none_are_not_found_by_any_method() {
    let stored = Stored::start().await;
    let owner = stored.user(1).await;
    let other = stored.user(2).await;
    let store = &stored.investments;
    let held = stored.holding(owner, "2").await;
    let bought = stored.read(owner).await.1[0].id();
    let archived = stored.open(other, AssetClass::Crypto).await;
    store.archive(other, archived.id, at(1)).await.unwrap();
    let change = InvestmentChange {
        name: Name::parse("Mío").unwrap(),
        institution: Institution::Nu,
        instrument: None,
    };

    for id in [held.id, archived.id, InvestmentId::generate()] {
        let codes = [
            store.update(other, id, change.clone(), at(5)).await.err(),
            store.archive(other, id, at(5)).await.err(),
            store
                .record(
                    other,
                    id,
                    movement_attempt(id, buy(5, "1", "1"), None),
                    None,
                    at(5),
                )
                .await
                .err(),
            store.delete(other, id, bought, at(5)).await.err(),
            stored.page(other, id, 50, None).await.err(),
        ]
        .map(|error| error.unwrap().code());
        assert_eq!(codes, ["INVESTMENT_NOT_FOUND"; 5]);
    }

    let (read, movements) = stored.read(owner).await;
    assert_eq!(read, held);
    assert_eq!(movements.len(), 1);
    assert_eq!(store.list(other).await.unwrap(), []);
}

#[tokio::test]
async fn the_investments_among_some_ids_are_the_person_s_the_archived_ones_too() {
    let stored = Stored::start().await;
    let (user, another) = (stored.user(1).await, stored.user(2).await);
    let active = stored.holding(user, "1.5").await;
    let archived = stored.open(user, AssetClass::Bank).await.id;
    stored.open(user, AssetClass::Bank).await;
    let theirs = stored.holding(another, "1").await.id;
    let archive = stored.investments.archive(user, archived, at(1)).await;
    archive.unwrap();

    let asked = [active.id, archived, theirs, InvestmentId::generate()];
    let mut found = stored.investments.among(user, &asked).await.unwrap();

    found.sort_by_key(|kept| kept.is_archived);
    assert_eq!(found.len(), 2);
    let expected = Kept {
        record: active,
        is_archived: false,
    };
    assert_eq!(found[0], expected);
    assert_eq!((found[1].record.id, found[1].is_archived), (archived, true));
}

#[tokio::test]
async fn an_emptied_investment_is_archived_and_its_movements_stay() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let held = stored.holding(user, "2").await;
    stored.record(user, &held, sell(1, "2")).await;

    stored
        .investments
        .archive(user, held.id, at(5))
        .await
        .unwrap();

    assert_eq!(stored.investments.list(user).await.unwrap(), []);
    assert_eq!(stored.archived_with(held.id).await, (true, Decimal::ZERO));
    assert_eq!(stored.movement_rows().await, 2);
}

#[tokio::test]
async fn two_sales_of_the_whole_holding_at_once_never_both_pass() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let held = stored.holding(user, "2").await;
    let store = &stored.investments;
    let mut holder = stored.row_locked(held.id).await;

    let (one, two, ()) = tokio::join!(
        store.record(
            user,
            held.id,
            movement_attempt(held.id, sell(1, "2"), None),
            None,
            at(1)
        ),
        store.record(
            user,
            held.id,
            movement_attempt(held.id, sell(1, "2"), None),
            None,
            at(1)
        ),
        async {
            stored.waiting_for_a_lock(2).await;
            sqlx::raw_sql("COMMIT").execute(&mut holder).await.unwrap();
        },
    );

    let (sold, refused): (Vec<_>, Vec<_>) = [one, two]
        .into_iter()
        .map(|sale| sale.map(Made::into_record))
        .partition(Result::is_ok);
    assert_eq!(sold.len(), 1);
    assert_eq!(
        refused[0].as_ref().unwrap_err().code(),
        "HOLDING_WOULD_BE_NEGATIVE"
    );
    let (read, movements) = stored.read(user).await;
    assert_same_investment(&sold[0].as_ref().unwrap().investment, &read);
    assert_eq!(figures(&read), expected("0", Some("10"), "0.00"));
    assert_eq!(movements.len(), 2);
}

/// Whichever comes first, the other then reads what it left: a buy already sold is not deleted,
/// and one already deleted is not sold.
#[tokio::test]
async fn a_sale_and_the_deletion_of_its_buy_at_once_never_both_pass() {
    let stored = Stored::start().await;
    let store = &stored.investments;

    let user = stored.user(1).await;
    let held = stored.holding(user, "2").await;
    let bought = stored.read(user).await.1[0].id();
    let mut holder = stored.row_locked(held.id).await;
    let (sold, refused, ()) = tokio::join!(
        store.record(
            user,
            held.id,
            movement_attempt(held.id, sell(1, "2"), None),
            None,
            at(1)
        ),
        async {
            stored.waiting_for_a_lock(1).await;
            store.delete(user, held.id, bought, at(1)).await
        },
        async {
            stored.waiting_for_a_lock(2).await;
            sqlx::raw_sql("COMMIT").execute(&mut holder).await.unwrap();
        },
    );
    assert_eq!(refused.unwrap_err().code(), "HOLDING_WOULD_BE_NEGATIVE");
    let (read, movements) = stored.read(user).await;
    assert_same_investment(&sold.unwrap().into_record().investment, &read);
    assert_eq!(figures(&read), expected("0", Some("10"), "0.00"));
    assert_eq!(movements.len(), 2);

    let user = stored.user(2).await;
    let held = stored.holding(user, "2").await;
    let bought = stored.read(user).await.1[0].id();
    let mut holder = stored.row_locked(held.id).await;
    let (deleted, refused, ()) = tokio::join!(
        store.delete(user, held.id, bought, at(1)),
        async {
            stored.waiting_for_a_lock(1).await;
            store
                .record(
                    user,
                    held.id,
                    movement_attempt(held.id, sell(1, "2"), None),
                    None,
                    at(1),
                )
                .await
        },
        async {
            stored.waiting_for_a_lock(2).await;
            sqlx::raw_sql("COMMIT").execute(&mut holder).await.unwrap();
        },
    );
    assert_eq!(refused.unwrap_err().code(), "HOLDING_WOULD_BE_NEGATIVE");
    let (read, movements) = stored.read(user).await;
    assert_same_investment(&deleted.unwrap().investment, &read);
    assert_eq!(figures(&read), expected("0", None, "0.00"));
    assert!(movements.is_empty());
}

/// Whichever comes first, the other then reads what it left: an archived investment takes no
/// deposit, and one that holds a deposit is not archived.
#[tokio::test]
async fn an_archive_and_a_deposit_at_once_never_leave_an_archived_investment_with_money() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let store = &stored.investments;
    let deposit = || cash(MovementKind::Deposit, 0, "50");

    let opened = stored.open(user, AssetClass::Bank).await;
    let mut holder = stored.row_locked(opened.id).await;
    let (archived, refused, ()) = tokio::join!(
        store.archive(user, opened.id, at(1)),
        async {
            stored.waiting_for_a_lock(1).await;
            store
                .record(
                    user,
                    opened.id,
                    movement_attempt(opened.id, deposit(), None),
                    None,
                    at(1),
                )
                .await
        },
        async {
            stored.waiting_for_a_lock(2).await;
            sqlx::raw_sql("COMMIT").execute(&mut holder).await.unwrap();
        },
    );
    archived.unwrap();
    assert_eq!(refused.unwrap_err().code(), "INVESTMENT_NOT_FOUND");
    assert_eq!(stored.archived_with(opened.id).await, (true, Decimal::ZERO));
    assert_eq!(stored.movement_rows().await, 0);

    let opened = stored.open(user, AssetClass::Bank).await;
    let mut holder = stored.row_locked(opened.id).await;
    let (recorded, refused, ()) = tokio::join!(
        store.record(
            user,
            opened.id,
            movement_attempt(opened.id, deposit(), None),
            None,
            at(1)
        ),
        async {
            stored.waiting_for_a_lock(1).await;
            store.archive(user, opened.id, at(1)).await
        },
        async {
            stored.waiting_for_a_lock(2).await;
            sqlx::raw_sql("COMMIT").execute(&mut holder).await.unwrap();
        },
    );
    recorded.unwrap();
    assert_eq!(refused.unwrap_err().code(), "INVESTMENT_NOT_EMPTY");
    assert_eq!(
        stored.archived_with(opened.id).await,
        (false, Decimal::from(50))
    );
}

#[tokio::test]
async fn a_person_at_the_limit_is_refused_and_an_archive_makes_room() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    let store = &stored.investments;
    stored.investments_of(other, 50).await;
    stored.investments_of(user, 49).await;
    let fiftieth = stored.open(user, AssetClass::Crypto).await;

    let refused = open(store, user, opening(AssetClass::Crypto), at(1)).await;
    store.archive(user, fiftieth.id, at(2)).await.unwrap();
    let after_the_archive = open(store, user, opening(AssetClass::Crypto), at(3)).await;

    assert_eq!(refused.unwrap_err().code(), "INVESTMENT_LIMIT_REACHED");
    after_the_archive.unwrap();
    assert_eq!(store.list(user).await.unwrap().len(), 50);
    assert_eq!(stored.investment_rows(user).await, 51);
}

#[tokio::test]
async fn a_person_with_200_investments_in_all_is_refused_though_one_alone_is_active() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let store = &stored.investments;
    stored.investments_of(user, 199).await;
    sqlx::query("UPDATE barras.investments SET archived_at = now(), quantity = 0, value = 0")
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    stored.open(user, AssetClass::Crypto).await;
    let refused = open(store, user, opening(AssetClass::Crypto), at(1)).await;

    assert_eq!(refused.unwrap_err().code(), "INVESTMENT_LIMIT_REACHED");
    assert_eq!(stored.investment_rows(user).await, 200);
}

/// The two meet at the person's lock under `INVS`, which a create must take before it counts; and
/// the lock of a create of an account, under `ACCT`, is none of theirs.
#[tokio::test]
async fn two_creates_at_once_at_49_leave_the_person_with_50() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let store = &stored.investments;
    stored.investments_of(user, 48).await;
    let person_lock = "SELECT pg_advisory_xact_lock(x'494E5653'::int, \
                           ('x' || right($1::uuid::text, 8))::bit(32)::int)";
    let account_lock = "SELECT pg_advisory_xact_lock(x'41434354'::int, \
                            ('x' || right($1::uuid::text, 8))::bit(32)::int)";
    let an_account_s = stored.locked_by(account_lock, user.as_uuid()).await;
    let mut holder = stored.locked_by(person_lock, user.as_uuid()).await;

    // Another person's create does not wait for this one's.
    let other = stored.user(2).await;
    stored.open(other, AssetClass::Crypto).await;
    let (one, two, ()) = tokio::join!(
        open(store, user, opening(AssetClass::Crypto), at(0)),
        open(store, user, opening(AssetClass::Crypto), at(0)),
        async {
            stored.waiting_for_a_lock(2).await;
            // Commits with one more, which the two can only count after the lock.
            sqlx::query(
                "INSERT INTO barras.investments \
                     (id, user_id, name, class, institution, currency, quantity, value, \
                      created_at, updated_at) \
                 VALUES (uuidv7(), $1, 'Oro', 'stocks', 'trii', 'COP', 0, 0, now(), now())",
            )
            .bind(user.as_uuid())
            .execute(&mut holder)
            .await
            .unwrap();
            sqlx::raw_sql("COMMIT").execute(&mut holder).await.unwrap();
        },
    );

    let (created, refused): (Vec<_>, Vec<_>) = [one, two].into_iter().partition(Result::is_ok);
    assert_eq!(created.len(), 1);
    assert_eq!(
        refused[0].as_ref().unwrap_err().code(),
        "INVESTMENT_LIMIT_REACHED"
    );
    assert_eq!(stored.investment_rows(user).await, 50);
    drop(an_account_s);
}

#[tokio::test]
async fn an_investment_takes_5000_movements_and_a_deletion_makes_room() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let store = &stored.investments;
    let opened = stored.open(user, AssetClass::Crypto).await;
    stored.buys_of(user, &opened, 4_999).await;
    let last = buy(9_999, "1", "10");

    let held = stored.record(user, &opened, last).await;
    let refused = store
        .record(
            user,
            opened.id,
            movement_attempt(opened.id, buy(10_000, "1", "10"), None),
            None,
            at(0),
        )
        .await;
    let after_the_deletion = store.delete(user, opened.id, last.id(), at(0)).await;
    let again = store
        .record(
            user,
            opened.id,
            movement_attempt(opened.id, buy(10_001, "1", "10"), None),
            None,
            at(0),
        )
        .await;

    assert_eq!(figures(&held), expected("5000", Some("10"), "50000.00"));
    assert_eq!(refused.unwrap_err().code(), "MOVEMENT_LIMIT_REACHED");
    assert_eq!(
        figures(&after_the_deletion.unwrap().investment),
        expected("4999", Some("10"), "49990.00")
    );
    assert_eq!(
        figures(&again.unwrap().into_record().investment),
        expected("5000", Some("10"), "50000.00")
    );
    assert_eq!(stored.movement_rows().await, 5_000);
}

#[tokio::test]
async fn two_records_at_once_at_4999_movements_leave_5000() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let store = &stored.investments;
    let opened = stored.open(user, AssetClass::Crypto).await;
    stored.buys_of(user, &opened, 4_999).await;
    let mut holder = stored.row_locked(opened.id).await;

    let (one, two, ()) = tokio::join!(
        store.record(
            user,
            opened.id,
            movement_attempt(opened.id, buy(0, "1", "10"), None),
            None,
            at(1)
        ),
        store.record(
            user,
            opened.id,
            movement_attempt(opened.id, buy(0, "1", "10"), None),
            None,
            at(1)
        ),
        async {
            stored.waiting_for_a_lock(2).await;
            sqlx::raw_sql("COMMIT").execute(&mut holder).await.unwrap();
        },
    );

    let (recorded, refused): (Vec<_>, Vec<_>) = [one, two].into_iter().partition(Result::is_ok);
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        refused[0].as_ref().unwrap_err().code(),
        "MOVEMENT_LIMIT_REACHED"
    );
    assert_eq!(stored.movement_rows().await, 5_000);
}

#[tokio::test]
async fn the_pages_give_every_movement_once_newest_first_and_then_by_id() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let opened = stored.open(user, AssetClass::Crypto).await;
    // Another investment of the same person, whose movements no page of the first gives.
    let beside = stored.open(user, AssetClass::Crypto).await;
    stored.buys_of(user, &beside, 3).await;
    // Two at one instant, on either side of the first page's edge, written against their order.
    let [oldest, lower, higher, newest] = [
        price_update_of(9, 0),
        price_update_of(1, 1),
        price_update_of(2, 1),
        price_update_of(3, 2),
    ];
    for movement in [higher, newest, oldest, lower] {
        stored.record(user, &opened, movement).await;
    }

    let first = stored.page(user, opened.id, 2, None).await.unwrap();
    assert_eq!(first.items, [newest, higher]);
    let cursor = first.next.unwrap();
    let second = stored
        .page(user, opened.id, 2, Some(&cursor))
        .await
        .unwrap();
    assert_eq!(second.items, [lower, oldest]);
    assert_eq!(second.next, None);

    let whole = stored.page(user, opened.id, 4, None).await.unwrap();
    assert_eq!(whole.items, [newest, higher, lower, oldest]);
    assert_eq!(whole.next, None);

    // The cursor is a position: it stands once the movement it was taken from is gone.
    stored
        .investments
        .delete(user, opened.id, higher.id(), at(5))
        .await
        .unwrap();
    let after_a_deletion = stored.page(user, opened.id, 2, Some(&cursor)).await;
    assert_eq!(after_a_deletion.unwrap().items, [lower, oldest]);

    // Past the oldest, the investment is still found: the page is empty, not refused.
    let past = MovementKey::of(&oldest).encode().unwrap();
    let nothing = stored.page(user, opened.id, 2, Some(&past)).await.unwrap();
    assert_eq!(nothing.items, []);
    assert_eq!(nothing.next, None);
}

#[tokio::test]
async fn a_movement_s_check_takes_the_figures_its_kind_carries_and_no_others() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let opened = stored.open(user, AssetClass::Stocks).await;

    for kind in MovementKind::ALL {
        for figures in 0..8 {
            let carries = |bit: u8, figure| (figures & bit != 0).then_some(figure);
            let columns = MovementColumns {
                kind: kind.code(),
                quantity: carries(1, "2"),
                unit_price: carries(2, "10"),
                amount: carries(4, "35"),
                ..MovementColumns::default()
            };
            let fitting = match kind {
                MovementKind::Buy | MovementKind::Sell => 1 | 2,
                MovementKind::PriceUpdate => 2,
                MovementKind::Dividend
                | MovementKind::Deposit
                | MovementKind::Withdrawal
                | MovementKind::Interest => 4,
            };
            let written = stored.insert_movement(user, &opened, columns).await;
            if figures == fitting {
                assert_eq!(written, None, "{}", kind.code());
                let page = stored.page(user, opened.id, 50, None).await.unwrap();
                assert!(page.items.iter().any(|read| read.kind() == *kind));
            } else {
                assert_eq!(
                    written,
                    refused_by("investment_movements_figures_fit_kind_check"),
                    "{} with {figures:03b}",
                    kind.code()
                );
            }
        }
    }
    // With no figure at all, which the shape of no kind fits, the kind is what is refused.
    for outside in ["transfer", "Buy", ""] {
        let columns = MovementColumns {
            kind: outside,
            quantity: None,
            unit_price: None,
            ..MovementColumns::default()
        };
        assert_eq!(
            stored.insert_movement(user, &opened, columns).await,
            refused_by("investment_movements_kind_check"),
            "{outside}"
        );
    }
}

/// 10^18, and 29 digits that count, on either side of the point.
const PAST_THE_BOUNDS: [&str; 5] = [
    "1000000000000000000",
    "123456789012345678.12345678912",
    "12345678901.123456789012345678",
    "100000000000000000.00000000001",
    "NaN",
];

#[tokio::test]
async fn a_movement_s_checks_hold_the_bounds_of_its_figures() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let opened = stored.open(user, AssetClass::Crypto).await;
    let buy = MovementColumns::default();
    let cash = MovementColumns {
        kind: "dividend",
        quantity: None,
        unit_price: None,
        amount: Some("0.01"),
        ..buy
    };

    for number in PAST_THE_BOUNDS {
        let quantity = MovementColumns {
            quantity: Some(number),
            ..buy
        };
        let unit_price = MovementColumns {
            unit_price: Some(number),
            ..buy
        };
        for (columns, constraint) in [
            (quantity, "investment_movements_quantity_bounds_check"),
            (unit_price, "investment_movements_unit_price_bounds_check"),
        ] {
            assert_eq!(
                stored.insert_movement(user, &opened, columns).await,
                refused_by(constraint),
                "{number}"
            );
        }
    }
    for (columns, constraint) in [
        (
            MovementColumns {
                quantity: Some("0"),
                ..buy
            },
            "investment_movements_quantity_check",
        ),
        (
            MovementColumns {
                unit_price: Some("-0.01"),
                ..buy
            },
            "investment_movements_unit_price_check",
        ),
        (
            MovementColumns {
                amount: Some("0"),
                ..cash
            },
            "investment_movements_amount_check",
        ),
        (
            MovementColumns {
                amount: Some("NaN"),
                ..cash
            },
            "investment_movements_amount_check",
        ),
        (
            MovementColumns {
                occurred_at: "1899-12-31 23:59:59.999999-05",
                ..buy
            },
            "investment_movements_occurred_at_check",
        ),
        (
            MovementColumns {
                occurred_at: "10000-01-01 00:00:00+00",
                ..buy
            },
            "investment_movements_occurred_at_check",
        ),
        (
            MovementColumns {
                occurred_at: "infinity",
                ..buy
            },
            "investment_movements_occurred_at_check",
        ),
    ] {
        assert_eq!(
            stored.insert_movement(user, &opened, columns).await,
            refused_by(constraint)
        );
    }
    for columns in [
        MovementColumns {
            unit_price: Some("0"),
            ..buy
        },
        cash,
        MovementColumns {
            occurred_at: "1900-01-01 00:00:00-05",
            ..buy
        },
        MovementColumns {
            occurred_at: "9999-12-31 23:59:59.999999+00",
            ..buy
        },
    ] {
        assert_eq!(
            stored.insert_movement(user, &opened, columns).await,
            None,
            "{}",
            columns.occurred_at
        );
    }
    let page = stored.page(user, opened.id, 50, None).await.unwrap();
    assert_eq!(page.items.len(), 4);
}

#[tokio::test]
async fn an_investment_s_checks_hold_its_class_its_currency_and_its_figures() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    for class in AssetClass::ALL {
        let columns = InvestmentColumns {
            class: class.code(),
            ..InvestmentColumns::default()
        };
        assert_eq!(stored.insert_investment(user, columns).await, None);
        let listed = stored.investments.list(user).await.unwrap();
        assert_eq!(listed.last().unwrap().class, *class);
    }
    for number in PAST_THE_BOUNDS {
        let quantity = InvestmentColumns {
            quantity: number,
            ..InvestmentColumns::default()
        };
        let last_price = InvestmentColumns {
            last_price: Some(number),
            ..InvestmentColumns::default()
        };
        for (columns, constraint) in [
            (quantity, "investments_quantity_bounds_check"),
            (last_price, "investments_last_price_bounds_check"),
        ] {
            assert_eq!(
                stored.insert_investment(user, columns).await,
                refused_by(constraint),
                "{number}"
            );
        }
    }
    for (columns, constraint) in [
        (
            InvestmentColumns {
                class: "gold",
                ..InvestmentColumns::default()
            },
            "investments_class_check",
        ),
        (
            InvestmentColumns {
                quantity: "-0.000000000000000001",
                ..InvestmentColumns::default()
            },
            "investments_quantity_check",
        ),
        (
            InvestmentColumns {
                last_price: Some("-0.01"),
                ..InvestmentColumns::default()
            },
            "investments_last_price_check",
        ),
        (
            InvestmentColumns {
                value: "-0.01",
                ..InvestmentColumns::default()
            },
            "investments_value_check",
        ),
        (
            InvestmentColumns {
                value: "NaN",
                ..InvestmentColumns::default()
            },
            "investments_value_check",
        ),
    ] {
        assert_eq!(
            stored.insert_investment(user, columns).await,
            refused_by(constraint)
        );
    }
    let off_the_list = InvestmentColumns {
        currency: "GBP",
        ..InvestmentColumns::default()
    };
    assert_eq!(
        stored.insert_investment(user, off_the_list).await,
        Some(("23503".to_owned(), "investments_currency_fkey".to_owned()))
    );
}

#[tokio::test]
async fn a_write_that_skips_the_repository_never_archives_what_is_still_held() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let held = stored.holding(user, "1").await;

    let archived = sqlx::query("UPDATE barras.investments SET archived_at = now() WHERE id = $1")
        .bind(held.id.as_uuid())
        .execute(&mut stored.connect().await)
        .await;

    assert_eq!(
        refusal(archived.unwrap_err()),
        refused_by("investments_archived_holds_nothing_check")
    );
}

#[tokio::test]
async fn a_movement_is_never_of_another_person_than_its_investment_s() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    let opened = stored.open(user, AssetClass::Crypto).await;

    assert_eq!(
        stored
            .insert_movement(other, &opened, MovementColumns::default())
            .await,
        Some((
            "23503".to_owned(),
            "investment_movements_investment_id_user_id_fkey".to_owned()
        ))
    );
}

/// `int_capital` shows what those two CHECKs take and refuse; an investment's are the same, letter
/// for letter, so that they cannot part.
#[tokio::test]
async fn an_investment_s_name_and_institution_take_the_checks_of_an_account_s() {
    let stored = Stored::start().await;
    let mut connection = stored.connect().await;

    for column in ["name", "institution"] {
        let definitions: Vec<String> = sqlx::query_scalar(
            "SELECT pg_get_constraintdef(oid) FROM pg_constraint \
             WHERE conname IN ('accounts_' || $1 || '_check', 'investments_' || $1 || '_check')",
        )
        .bind(column)
        .fetch_all(&mut connection)
        .await
        .unwrap();

        let [one, two] = definitions.try_into().unwrap();
        assert_eq!(one, two);
    }
}

#[tokio::test]
async fn deleting_the_person_or_the_investment_deletes_the_movements() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    stored.holding(user, "1").await;
    stored.holding(user, "1").await;
    let theirs = stored.holding(other, "1").await;
    assert_eq!(stored.movement_rows().await, 3);

    sqlx::query("DELETE FROM barras.users WHERE id = $1")
        .bind(user.as_uuid())
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    assert_eq!(stored.investment_rows(user).await, 0);
    assert_eq!(stored.read(other).await.0, theirs);
    assert_eq!(stored.movement_rows().await, 1);

    sqlx::query("DELETE FROM barras.investments WHERE id = $1")
        .bind(theirs.id.as_uuid())
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    assert_eq!(stored.movement_rows().await, 0);
}

#[tokio::test]
async fn postgres_rounds_money_and_works_out_a_value_to_the_cent_the_domain_does() {
    let stored = Stored::start().await;
    let mut connection = stored.connect().await;

    for amount in [
        "0.005",
        "0.015",
        "0.025",
        "1.005",
        "2.675",
        "0.0049999",
        "0.0050001",
        "7",
    ] {
        for amount in [decimal(amount), -decimal(amount)] {
            let rounded: Decimal = sqlx::query_scalar("SELECT round($1::text::numeric, 2)")
                .bind(amount.to_string())
                .fetch_one(&mut connection)
                .await
                .unwrap();
            assert_eq!(round_money(amount), rounded, "{amount}");
        }
    }
    for (quantity, price) in [
        ("0.5", "0.01"),
        ("2.5", "0.01"),
        ("0.000000000000000001", "4999999999999999.999999999"),
        ("0.000000000000000001", "999999999999999999.9999999999"),
        ("0.000000000000000001", "0.000000000000000001"),
        ("1.234567890123456789", "9.876543210987654321"),
        ("1.002493765586034913", "1.0025"),
        ("1.002493765586034912", "1.0025"),
        ("0", "999999999999999999.9999999999"),
        ("999999999999999999.9949999999", "1"),
        ("999999999999999999.995", "1"),
        ("999999999", "1000000001"),
        ("1000000000", "1000000000"),
        (
            "999999999.999999999999999999",
            "999999999.999999999999999999",
        ),
        (
            "999999999999999999.9999999999",
            "999999999999999999.9999999999",
        ),
    ] {
        // Null where the product is past what the domain, and `numeric(20,2)`, hold.
        let expected: Option<Decimal> = sqlx::query_scalar(
            "SELECT CASE WHEN value < 1e18 THEN value END \
             FROM round($1::text::numeric * $2::text::numeric, 2) AS value",
        )
        .bind(quantity)
        .bind(price)
        .fetch_one(&mut connection)
        .await
        .unwrap();
        let held = HeldQuantity::new(decimal(quantity)).unwrap();
        let value = holding::value(held, UnitPrice::parse(price).unwrap());
        assert_eq!(
            value.ok().map(|value| value.amount()),
            expected,
            "{quantity} at {price}"
        );
    }
}

#[tokio::test]
async fn a_row_its_types_refuse_answers_an_outage_that_names_its_table() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let held = stored.holding(user, "1").await;
    let store = &stored.investments;
    // Codes no type has, which the rows can hold only once their CHECKs are gone.
    sqlx::raw_sql(
        "ALTER TABLE barras.investment_movements \
             DROP CONSTRAINT investment_movements_kind_check, \
             DROP CONSTRAINT investment_movements_figures_fit_kind_check; \
         UPDATE barras.investment_movements SET kind = 'transfer';",
    )
    .execute(&mut stored.connect().await)
    .await
    .unwrap();

    let unreadable_movement = [
        store
            .record(
                user,
                held.id,
                movement_attempt(held.id, buy(1, "1", "1"), None),
                None,
                at(1),
            )
            .await
            .err(),
        store
            .delete(user, held.id, MovementId::generate(), at(1))
            .await
            .err(),
        stored.page(user, held.id, 50, None).await.err(),
    ];
    sqlx::raw_sql(
        "ALTER TABLE barras.investments DROP CONSTRAINT investments_class_check; \
         UPDATE barras.investments SET class = 'gold';",
    )
    .execute(&mut stored.connect().await)
    .await
    .unwrap();
    let unreadable_investment = [
        store.list(user).await.err(),
        store.archive(user, held.id, at(1)).await.err(),
    ];

    for (errors, sentence) in [
        (
            &unreadable_movement[..],
            "a row of barras.investment_movements cannot be read",
        ),
        (
            &unreadable_investment[..],
            "a row of barras.investments cannot be read",
        ),
    ] {
        for error in errors {
            let error = error.as_ref().unwrap();
            assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
            let cause = std::error::Error::source(error).map(ToString::to_string);
            assert_eq!(cause.as_deref(), Some(sentence));
        }
    }
    assert_eq!(stored.movement_rows().await, 1);
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage_for_every_method() {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(7).unwrap());
    let store = CapitalInvestmentRepository::new(&pools);
    let user = UserId::from_uuid(Uuid::from_u128(1));
    let id = InvestmentId::generate();
    let change = InvestmentChange {
        name: Name::parse("Otro").unwrap(),
        institution: Institution::Nu,
        instrument: None,
    };

    let (list, create, update, archive, record, delete, movements) = tokio::join!(
        store.list(user),
        open(&store, user, opening(AssetClass::Crypto), at(0)),
        store.update(user, id, change, at(0)),
        store.archive(user, id, at(0)),
        store.record(
            user,
            id,
            movement_attempt(id, buy(0, "1", "1"), None),
            None,
            at(0)
        ),
        store.delete(user, id, MovementId::generate(), at(0)),
        store.movements(user, id, PageLimit::new(20).unwrap(), None),
    );

    let among = store.among(user, &[id]).await;
    assert_eq!(among.unwrap_err().code(), "CAPITAL_UNAVAILABLE");
    let codes = [
        list.unwrap_err().code(),
        create.unwrap_err().code(),
        update.unwrap_err().code(),
        archive.unwrap_err().code(),
        record.unwrap_err().code(),
        delete.unwrap_err().code(),
        movements.unwrap_err().code(),
    ];
    assert_eq!(codes, ["CAPITAL_UNAVAILABLE"; 7]);
}
