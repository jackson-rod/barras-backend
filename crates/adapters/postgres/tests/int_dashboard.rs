//! What Home is put together from in Postgres, against a real one in a container of each test's own:
//! the person's own active holdings, and nobody else's; the price each investment had at the end of
//! a past day; the snapshots of the baseline days alone; the latest ten movements, without price
//! updates; all of it of one moment, whatever is recorded meanwhile; and a failure the one code of
//! an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::future::poll_fn;
use std::num::NonZeroU32;
use std::pin::pin;
use std::task::Poll;

use barras_adapter_postgres::{
    CapitalAccountRepository, CapitalDashboardRepository, CapitalInvestmentRepository, DatabaseUrl,
    Pools, migrate,
};
use barras_capital::domain::account::{Account, AccountChange, AccountId, NewAccount};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::activity::ACTIVITY_LIMIT;
use barras_capital::domain::amount::{Amount, Value};
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::balance::Balance;
use barras_capital::domain::dashboard::{DaySum, StoredCapital};
use barras_capital::domain::dashboard_holding::PricedInvestment;
use barras_capital::domain::investment::{Investment, InvestmentId, NewInvestment};
use barras_capital::domain::movement::{Movement, MovementFigures, MovementId};
use barras_capital::domain::movement_kind::MovementKind;
use barras_capital::domain::name::Name;
use barras_capital::domain::periods::{Periods, end_of};
use barras_capital::domain::quantity::{Quantity, UnitPrice};
use barras_capital::ports::{AccountStore, DashboardStore, InvestmentStore};
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{AppError, Currency, Institution, UserId};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::macros::date;
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

const TODAY: Date = date!(2026 - 12 - 19);

struct Stored {
    container: PostgresContainer,
    accounts: CapitalAccountRepository,
    investments: CapitalInvestmentRepository,
    dashboard: CapitalDashboardRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        let size = NonZeroU32::new(4).unwrap();
        let pools = Pools::new("barras-api", &url, &url, size);
        // Home is read from the read pool: here the primary of its pools is out of reach.
        let read_alone = Pools::new("barras-api", &out_of_reach(), &url, size);
        Self {
            accounts: CapitalAccountRepository::new(&pools),
            investments: CapitalInvestmentRepository::new(&pools),
            dashboard: CapitalDashboardRepository::new(&read_alone),
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    async fn user(&self) -> UserId {
        let id = UserId::generate();
        sqlx::query(
            "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ($1, $1 || '@example.com', 'trader', now())",
        )
        .bind(id.as_uuid())
        .execute(&mut self.connect().await)
        .await
        .unwrap();
        id
    }

    async fn account(&self, user: UserId, balance: i64) -> Account {
        let new = NewAccount {
            id: AccountId::generate(),
            name: Name::parse("Ahorros").unwrap(),
            kind: AccountKind::Bank,
            institution: Some(Institution::Nu),
            currency: Currency::COP,
            balance: Balance::new(Decimal::new(balance, 2)).unwrap(),
        };
        self.accounts.create(user, new, noon(TODAY)).await.unwrap()
    }

    /// An investment of `user` with `movements`, as the last of them leaves it.
    async fn investment(
        &self,
        user: UserId,
        class: AssetClass,
        movements: &[Movement],
    ) -> Investment {
        let new = NewInvestment {
            id: InvestmentId::generate(),
            name: Name::parse("Una inversión").unwrap(),
            class,
            institution: Institution::Other,
            currency: Currency::USD,
        };
        let opened = self.investments.create(user, new, noon(TODAY)).await;
        let mut investment = opened.unwrap();
        for movement in movements {
            let recorded = self
                .investments
                .record(user, investment.id, *movement, noon(TODAY))
                .await;
            investment = recorded.unwrap().investment;
        }
        investment
    }

    async fn snapshot(&self, user: UserId, day: Date, class: AssetClass, amount: i64) {
        sqlx::query(
            "INSERT INTO barras.capital_snapshots (user_id, day, class, currency, amount) \
             VALUES ($1, $2, $3, 'COP', $4)",
        )
        .bind(user.as_uuid())
        .bind(day)
        .bind(class.code())
        .bind(Decimal::new(amount, 2))
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    async fn read(&self, user: UserId) -> StoredCapital {
        let baselines = Periods::before(TODAY);
        self.dashboard.read(user, baselines).await.unwrap()
    }

    /// The unit prices of the person's one investment at the end of the baseline days, as text.
    async fn past_prices(&self, user: UserId) -> Periods<Option<String>> {
        let [priced] = self.read(user).await.investments.try_into().unwrap();
        let PricedInvestment { past_prices, .. } = priced;
        past_prices.map(|price| price.map(|price| price.decimal().to_string()))
    }

    /// Returns once a session of the database waits for a lock, polled from a connection of its
    /// own, which sees each poll afresh.
    async fn waiting_for_a_lock(&self) {
        let mut watcher = self.connect().await;
        let mut waiting: i64 = 0;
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
        assert_eq!(waiting, 1, "the sessions waiting for a lock");
    }
}

/// The URL of a database nobody serves.
fn out_of_reach() -> DatabaseUrl {
    let port = closed_port();
    DatabaseUrl::parse(&format!("postgres://barras:secret@127.0.0.1:{port}/barras")).unwrap()
}

fn noon(day: Date) -> OffsetDateTime {
    end_of(day) - Duration::hours(12)
}

fn movement(kind: MovementKind, at: OffsetDateTime, figures: MovementFigures) -> Movement {
    Movement::new(MovementId::generate(), kind, at, figures).unwrap()
}

fn trade(kind: MovementKind, at: OffsetDateTime, unit_price: &str) -> Movement {
    let figures = MovementFigures::Trade {
        quantity: Quantity::parse("2").unwrap(),
        unit_price: UnitPrice::parse(unit_price).unwrap(),
    };
    movement(kind, at, figures)
}

fn buy(at: OffsetDateTime, unit_price: &str) -> Movement {
    trade(MovementKind::Buy, at, unit_price)
}

fn price_update(at: OffsetDateTime, unit_price: &str) -> Movement {
    let unit_price = UnitPrice::parse(unit_price).unwrap();
    movement(
        MovementKind::PriceUpdate,
        at,
        MovementFigures::Price { unit_price },
    )
}

fn cash(kind: MovementKind, at: OffsetDateTime) -> Movement {
    let amount = Amount::new(Decimal::new(500, 2)).unwrap();
    movement(kind, at, MovementFigures::Cash { amount })
}

/// The movement as it is, under the id `n`, for the order of those at one instant.
fn under_id(n: u128, of: Movement) -> Movement {
    let id = MovementId::from_uuid(Uuid::from_u128(
        0x0191_0000_0000_7000_8000_0000_0000_0000 + n,
    ));
    Movement::new(id, of.kind(), of.occurred_at(), of.figures()).unwrap()
}

/// Polls `future` each time it asks to be, and drops it at its `wait`-th wait, the first being 1;
/// whether it finished before.
async fn dropped_at_wait(wait: usize, future: impl Future) -> bool {
    let mut future = pin!(future);
    let mut waited = 0;
    poll_fn(|context| {
        if future.as_mut().poll(context).is_ready() {
            return Poll::Ready(true);
        }
        waited += 1;
        if waited == wait {
            return Poll::Ready(false);
        }
        Poll::Pending
    })
    .await
}

fn prices(
    one_day: Option<&str>,
    seven_days: Option<&str>,
    thirty_days: Option<&str>,
) -> Periods<Option<String>> {
    let prices = Periods {
        one_day,
        seven_days,
        thirty_days,
    };
    prices.map(|price| price.map(str::to_owned))
}

#[tokio::test]
async fn a_person_s_own_active_holdings_are_read_and_nobody_else_s() {
    let stored = Stored::start().await;
    let (person, other) = (stored.user().await, stored.user().await);
    let day = noon(TODAY);
    let account = stored.account(person, 100_010).await;
    let bought = buy(day, "10.5");
    let investment = stored
        .investment(person, AssetClass::Crypto, &[bought])
        .await;
    // Both are archived, so neither is read; the movements of the second still happened.
    let closed = stored.account(person, 0).await;
    stored
        .accounts
        .archive(person, closed.id, day)
        .await
        .unwrap();
    let before = day - Duration::hours(1);
    let round_trip = [
        buy(before - Duration::hours(1), "3"),
        trade(MovementKind::Sell, before, "4"),
    ];
    let sold = stored
        .investment(person, AssetClass::Stocks, &round_trip)
        .await;
    stored
        .investments
        .archive(person, sold.id, day)
        .await
        .unwrap();
    stored.account(other, 5).await;
    stored
        .investment(other, AssetClass::Crypto, &[buy(day, "7")])
        .await;
    stored
        .snapshot(other, date!(2026 - 12 - 18), AssetClass::Bank, 5)
        .await;

    let home = stored.read(person).await;

    assert_eq!(home.accounts, [account]);
    let [held] = home.investments.try_into().unwrap();
    assert_eq!(
        held,
        PricedInvestment {
            investment: investment.clone(),
            past_prices: Periods::default()
        }
    );
    assert_eq!(home.snapshots, []);
    let [latest, sale, purchase] = home.activity.try_into().unwrap();
    assert_eq!(
        [latest.movement, sale.movement, purchase.movement],
        [bought, round_trip[1], round_trip[0]]
    );
    assert_eq!(
        (
            latest.investment,
            latest.name,
            latest.class,
            latest.currency
        ),
        (
            investment.id,
            investment.name,
            investment.class,
            investment.currency
        )
    );
    assert_eq!((sale.investment, sale.class), (sold.id, AssetClass::Stocks));
}

#[tokio::test]
async fn a_person_with_nothing_has_nothing_to_read() {
    let stored = Stored::start().await;
    let person = stored.user().await;
    assert_eq!(stored.read(person).await, StoredCapital::default());
}

#[tokio::test]
async fn a_past_price_is_the_latest_before_the_end_of_its_day() {
    let stored = Stored::start().await;
    let person = stored.user().await;
    let Periods {
        one_day,
        seven_days,
        thirty_days,
    } = Periods::before(TODAY).map(end_of);
    let movements = [
        buy(seven_days - Duration::MICROSECOND, "7"),
        // Dated at the midnight, so of the next day.
        price_update(seven_days, "70"),
        under_id(2, price_update(one_day - Duration::HOUR, "2")),
        under_id(1, price_update(one_day - Duration::HOUR, "1")),
        // Newer, and without a price.
        cash(MovementKind::Dividend, one_day - Duration::MINUTE),
        price_update(one_day, "100"),
    ];
    stored
        .investment(person, AssetClass::Stocks, &movements)
        .await;

    assert_eq!(
        stored.past_prices(person).await,
        prices(Some("2"), Some("7"), None)
    );

    let early = [buy(thirty_days - Duration::DAY, "30.000000000000000001")];
    let holder = stored.user().await;
    stored.investment(holder, AssetClass::Crypto, &early).await;
    let kept = Some("30.000000000000000001");
    assert_eq!(stored.past_prices(holder).await, prices(kept, kept, kept));
}

#[tokio::test]
async fn a_bank_product_has_no_past_price() {
    let stored = Stored::start().await;
    let person = stored.user().await;
    let deposit = cash(MovementKind::Deposit, noon(date!(2026 - 10 - 01)));
    stored
        .investment(person, AssetClass::Bank, &[deposit])
        .await;
    assert_eq!(stored.past_prices(person).await, prices(None, None, None));
}

#[tokio::test]
async fn only_the_snapshots_of_the_baseline_days_are_read() {
    let stored = Stored::start().await;
    let person = stored.user().await;
    for days in [0, 1, 2, 6, 7, 8, 29, 30, 31] {
        let day = TODAY - Duration::days(days);
        stored
            .snapshot(person, day, AssetClass::Bank, days * 100)
            .await;
    }
    stored
        .snapshot(person, date!(2026 - 12 - 18), AssetClass::Crypto, 250)
        .await;

    let mut read = stored.read(person).await.snapshots;
    read.sort_by_key(|sum| (sum.day, sum.class.code()));

    let sum = |day, class, amount| DaySum {
        day,
        class,
        currency: Currency::COP,
        amount: Value::new(Decimal::new(amount, 2)).unwrap(),
    };
    assert_eq!(
        read,
        [
            sum(date!(2026 - 11 - 19), AssetClass::Bank, 3_000),
            sum(date!(2026 - 12 - 12), AssetClass::Bank, 700),
            sum(date!(2026 - 12 - 18), AssetClass::Bank, 100),
            sum(date!(2026 - 12 - 18), AssetClass::Crypto, 250),
        ]
    );
}

#[tokio::test]
async fn the_activity_is_the_latest_movements_without_price_updates() {
    let stored = Stored::start().await;
    let person = stored.user().await;
    let start = noon(date!(2026 - 12 - 01));
    let at = |hours: usize| start + Duration::HOUR * i32::try_from(hours).unwrap();
    let mut bought: Vec<Movement> = (0..=ACTIVITY_LIMIT).map(|n| buy(at(n), "10")).collect();
    // At the instant of the latest buy, which the larger id then follows.
    let last = bought.len() - 1;
    bought[last] = under_id(1, bought[last]);
    let tie = under_id(2, cash(MovementKind::Dividend, at(last)));
    let later = price_update(at(last + 1), "11");
    stored.investment(person, AssetClass::Crypto, &bought).await;
    stored
        .investment(
            person,
            AssetClass::Stocks,
            &[buy(start - Duration::DAY, "1"), tie, later],
        )
        .await;

    let read = stored.read(person).await.activity;

    let read: Vec<Movement> = read.into_iter().map(|activity| activity.movement).collect();
    let newest = bought.into_iter().rev().take(ACTIVITY_LIMIT - 1);
    assert_eq!(read, std::iter::once(tie).chain(newest).collect::<Vec<_>>());
}

/// The total and the activity are read by different statements: a movement recorded between two of
/// them shows in both or in neither.
#[tokio::test]
async fn everything_is_read_at_one_moment() {
    let stored = Stored::start().await;
    let person = stored.user().await;
    let before = buy(noon(TODAY), "10");
    let investment = stored
        .investment(person, AssetClass::Crypto, &[before])
        .await;
    // The snapshots are read after the investments and before the activity, so the read stops
    // between the two for as long as their table is locked.
    let mut holder = stored.connect().await;
    let mut lock = holder.begin().await.unwrap();
    sqlx::query("LOCK TABLE barras.capital_snapshots IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();

    let (home, ()) = tokio::join!(stored.read(person), async {
        stored.waiting_for_a_lock().await;
        let meanwhile = buy(noon(TODAY), "20");
        let recorded = stored
            .investments
            .record(person, investment.id, meanwhile, noon(TODAY))
            .await;
        recorded.unwrap();
        lock.commit().await.unwrap();
    });

    let held: Vec<&Investment> = home
        .investments
        .iter()
        .map(|held| &held.investment)
        .collect();
    assert_eq!(held, [&investment]);
    let activity: Vec<Movement> = home
        .activity
        .iter()
        .map(|activity| activity.movement)
        .collect();
    assert_eq!(activity, [before]);
    assert_eq!(stored.read(person).await.activity.len(), 2);
}

/// An app that closes its connection, or a request out of time, drops the read wherever it waits.
/// The connection it held goes back to the pool, where a write takes it next when one pool serves
/// both roles: here it is the pool's only one.
#[tokio::test]
async fn a_read_dropped_wherever_it_waits_leaves_its_connection_fit_for_a_write() {
    let stored = Stored::start().await;
    let person = stored.user().await;
    let url = DatabaseUrl::parse(stored.container.url()).unwrap();
    let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(1).unwrap());
    let dashboard = CapitalDashboardRepository::new(&pools);
    let accounts = CapitalAccountRepository::new(&pools);
    let mut account = stored.account(person, 0).await;

    let mut waits = 0;
    loop {
        waits += 1;
        let read = dashboard.read(person, Periods::before(TODAY));
        let finished = dropped_at_wait(waits, read).await;

        let change = AccountChange {
            name: account.name.clone(),
            institution: account.institution,
            balance: Balance::new(Decimal::from(waits)).unwrap(),
        };
        let written = accounts
            .update(person, account.id, change, noon(TODAY))
            .await;
        account = written.unwrap_or_else(|error| panic!("dropped at wait {waits}: {error:?}"));
        let [read] = stored.read(person).await.accounts.try_into().unwrap();
        assert_eq!(read, account, "dropped at wait {waits}");
        if finished {
            break;
        }
    }
    // The opening, the four statements and the `COMMIT` each wait at least once.
    assert!(waits > 6, "the read finished at wait {waits}");
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage() {
    let url = out_of_reach();
    let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(2).unwrap());

    let refused = CapitalDashboardRepository::new(&pools)
        .read(UserId::generate(), Periods::before(TODAY))
        .await;

    assert_eq!(refused.unwrap_err().code(), "CAPITAL_UNAVAILABLE");
}
