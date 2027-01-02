//! Billing in Postgres, against a real one in a container of each test's own (BAR-54 plan R4, R8,
//! R11): the id made once, by two requests at once too; a reading kept whole, and read back as the
//! fake answers it; two readings at once, of which the later stays whichever ends first; one that
//! waits for a purge, one that a job passes over, and a purge that passes over a reading; the pages
//! of the hourly job, and one it could not read put off; the notices, their repeats and their end; the id a purge leaves behind with
//! nothing that says whose; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use barras_adapter_postgres::{
    DatabaseUrl, DeletionRepository, NoticeRepository, Pools, RemovalRepository,
    SubscriptionRepository, migrate,
};
use barras_billing::application::{GetPlan, RenewSubscriptions, RenewSubscriptionsInput};
use barras_billing::domain::customer::Customer;
use barras_billing::domain::external_text::{NoticeId, NoticeKind};
use barras_billing::domain::reading::{CustomerAnswer, NewReading, Prompt, Reading};
use barras_billing::domain::subscription::{
    PurchaseEnvironment, Store, Subscription, SubscriptionState,
};
use barras_billing::ports::{DueCustomer, Kept, NoticeStore, RemovalStore, SubscriptionStore};
use barras_billing::testing::{Fakes, at_hour, customer_id, subscription};
use barras_identity::ports::{Purge, PurgeStore};
use barras_kernel::{AppError, Plan, UserId};
use barras_testkit::{PostgresContainer, closed_port};
use sqlx::{Connection, PgConnection, PgPool, Postgres, Transaction};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

struct Stored {
    container: PostgresContainer,
    pools: Pools,
    store: SubscriptionRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(6).unwrap());
        Self {
            store: SubscriptionRepository::new(&pools),
            pools,
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    /// A person with no id at RevenueCat.
    async fn user(&self, n: u8) -> UserId {
        let id = Uuid::from_u128(0x0190_0000_0000_7000_8000_0000_0000_0000 + u128::from(n));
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

    /// A person whose id at RevenueCat is `customer_id(n)`, never read.
    async fn customer(&self, n: u8) -> Customer {
        let user = self.user(n).await;
        let id = self
            .store
            .keep_customer(user, customer_id(n), at_hour(0))
            .await
            .unwrap();
        Customer { user, id }
    }

    /// Asks for the person's deletion, due already and warned.
    async fn ask_deletion(&self, user: UserId) {
        sqlx::query(
            "INSERT INTO barras.account_deletions \
                 (id, user_id, address_digest, requested_at, due_at, warned_at) \
             VALUES (uuidv7(), $1, sha256($2::text::bytea), now() - interval '40 days', \
                     now() - interval '1 day', now() - interval '3 days')",
        )
        .bind(user.as_uuid())
        .bind(user.to_string())
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    async fn purge(&self, user: UserId) -> Purge {
        DeletionRepository::new(&self.pools)
            .purge(user, OffsetDateTime::now_utc())
            .await
            .unwrap()
    }

    /// Commits `holder` once `waiting` statements wait for a lock, within 5 seconds.
    async fn commit_once_waited_for(&self, holder: Transaction<'_, Postgres>, waiting: i64) {
        let mut watcher = self.connect().await;
        let waited = async {
            loop {
                let now: i64 =
                    sqlx::query_scalar("SELECT count(*) FROM pg_locks WHERE NOT granted")
                        .fetch_one(&mut watcher)
                        .await
                        .unwrap();
                if now >= waiting {
                    break;
                }
                tokio::time::sleep(StdDuration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(StdDuration::from_secs(5), waited)
            .await
            .expect("the statements did not wait for the transaction held");
        holder.commit().await.unwrap();
    }

    async fn count(&self, table: &str) -> String {
        self.container
            .psql(&format!("SELECT count(*) FROM barras.{table}"))
    }
}

fn known(started_at: OffsetDateTime, subscriptions: Vec<Subscription>) -> NewReading {
    NewReading {
        started_at,
        prompt: Prompt::Job,
        answer: CustomerAnswer::Known(subscriptions),
    }
}

fn reading(started_at: OffsetDateTime, subscriptions: Vec<Subscription>) -> Reading {
    Reading {
        started_at,
        subscriptions,
    }
}

/// One with nothing in common with `subscription(id)` but its id.
fn other(id: &str) -> Subscription {
    Subscription {
        gives_access: false,
        ends_at: None,
        renews: false,
        state: SubscriptionState::InBillingRetry,
        store: Store::Unknown,
        environment: PurchaseEnvironment::Test,
        management_link: None,
        ..subscription(id)
    }
}

#[tokio::test]
async fn an_id_is_made_once_even_by_two_requests_at_once() {
    let stored = Stored::start().await;
    let ana = stored.user(1).await;
    assert_eq!(stored.store.customer(ana).await.unwrap(), None);
    let pool = PgPool::connect(stored.container.url()).await.unwrap();
    let mut first = pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO barras.billing_customers (user_id, customer_id, created_at) \
         VALUES ($1, $2, now())",
    )
    .bind(ana.as_uuid())
    .bind(customer_id(1).expose())
    .execute(&mut *first)
    .await
    .unwrap();

    let second = stored.store.keep_customer(ana, customer_id(2), at_hour(0));
    let (second, ()) = tokio::join!(second, stored.commit_once_waited_for(first, 1));

    assert_eq!(second.unwrap(), customer_id(1));
    let kept = Customer {
        user: ana,
        id: customer_id(1),
    };
    assert_eq!(stored.store.customer(ana).await.unwrap(), Some(kept));
}

#[tokio::test]
async fn nobody_gets_an_id_once_their_account_is_gone() {
    let stored = Stored::start().await;

    let failed = stored
        .store
        .keep_customer(UserId::generate(), customer_id(1), at_hour(0))
        .await;

    assert_eq!(failed.unwrap_err().code(), "BILLING_UNAVAILABLE");
}

#[tokio::test]
async fn a_reading_takes_the_place_of_all_that_was_held_and_reads_back_whole() {
    let stored = Stored::start().await;
    let ana = stored.customer(1).await;
    let bob = stored.customer(2).await;
    assert_eq!(stored.store.reading(ana.user).await.unwrap(), None);
    let first = reading(at_hour(1), vec![other("a"), subscription("b")]);

    let kept = stored
        .store
        .keep(ana, known(at_hour(1), first.subscriptions.clone()))
        .await
        .unwrap();
    assert_eq!(
        kept,
        Kept::Replaced {
            before: None,
            after: first.clone()
        }
    );
    assert_eq!(
        stored.store.reading(ana.user).await.unwrap(),
        Some(first.clone())
    );

    // A transfer: for a moment both hold it.
    let shared = vec![subscription("b")];
    let bobs = stored.store.keep(bob, known(at_hour(1), shared)).await;
    assert!(matches!(bobs.unwrap(), Kept::Replaced { .. }));

    let nothing = stored.store.keep(ana, known(at_hour(2), vec![])).await;
    assert_eq!(
        nothing.unwrap(),
        Kept::Replaced {
            before: Some(first),
            after: reading(at_hour(2), vec![]),
        }
    );
    let held = stored.store.reading(ana.user).await.unwrap();
    assert_eq!(held, Some(reading(at_hour(2), vec![])));
    assert_eq!(stored.count("subscriptions").await, "1", "Bob's stays");
}

#[tokio::test]
async fn the_readings_of_many_are_each_the_one_it_has_and_nobody_else_s() {
    let stored = Stored::start().await;
    let [ana, luis, never_read, other] = [
        stored.customer(1).await,
        stored.customer(2).await,
        stored.customer(3).await,
        stored.customer(4).await,
    ];
    for (customer, ids) in [(ana, vec!["a", "b"]), (luis, vec![]), (other, vec!["c"])] {
        let reading = NewReading {
            started_at: at_hour(1),
            prompt: Prompt::Job,
            answer: CustomerAnswer::Known(ids.into_iter().map(subscription).collect()),
        };
        stored.store.keep(customer, reading).await.unwrap();
    }
    let asked = [ana, luis, never_read].map(|customer| customer.user);

    let readings = stored.store.readings(&asked).await.unwrap();

    assert_eq!(readings.len(), 2);
    for user in [ana.user, luis.user] {
        let alone = stored.store.reading(user).await.unwrap();
        assert_eq!(readings.get(&user), alone.as_ref());
    }
    assert_eq!(readings[&ana.user].subscriptions.len(), 2);
}

#[tokio::test]
async fn a_reading_that_started_earlier_or_that_is_refused_writes_nothing() {
    let stored = Stored::start().await;
    let ana = stored.customer(1).await;
    let held = reading(at_hour(5), vec![subscription("a")]);
    let started = known(at_hour(5), held.subscriptions.clone());
    stored.store.keep(ana, started).await.unwrap();

    let late = stored.store.keep(ana, known(at_hour(4), vec![])).await;
    let stranger = NewReading {
        started_at: at_hour(6),
        prompt: Prompt::Notice,
        answer: CustomerAnswer::Unknown,
    };
    let refused = stored.store.keep(ana, stranger).await;

    assert_eq!(late.unwrap(), Kept::Later(held.clone()));
    assert_eq!(refused.unwrap(), Kept::Refused);
    assert_eq!(stored.store.reading(ana.user).await.unwrap(), Some(held));
}

#[tokio::test]
async fn a_time_finer_than_postgres_keeps_reads_back_as_it_was_answered() {
    let stored = Stored::start().await;
    let ana = stored.customer(1).await;
    let at = at_hour(1) + Duration::nanoseconds(1_234_567);

    let kept = stored.store.keep(ana, known(at, vec![])).await.unwrap();

    let Kept::Replaced { after, .. } = kept else {
        panic!("{kept:?}");
    };
    assert_eq!(stored.store.reading(ana.user).await.unwrap(), Some(after));
}

// The first has the row and has not written; the second, which started later or earlier, waits.
#[tokio::test]
async fn of_two_readings_at_once_the_one_that_started_later_stays() {
    let stored = Stored::start().await;
    for (n, started, stays) in [(1, 9, at_hour(9)), (2, 7, at_hour(8))] {
        let customer = stored.customer(n).await;
        let pool = PgPool::connect(stored.container.url()).await.unwrap();
        let mut first = pool.begin().await.unwrap();
        // The reading of 8 o'clock, held open with its writes made.
        sqlx::query("SELECT 1 FROM barras.billing_customers WHERE user_id = $1 FOR UPDATE")
            .bind(customer.user.as_uuid())
            .execute(&mut *first)
            .await
            .unwrap();
        sqlx::query("UPDATE barras.billing_customers SET read_at = $2 WHERE user_id = $1")
            .bind(customer.user.as_uuid())
            .bind(at_hour(8))
            .execute(&mut *first)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO barras.subscriptions (user_id, subscription_id, gives_access, renews, \
                 state, store, environment) \
             VALUES ($1, 'first', true, false, 'active', 'app_store', 'production')",
        )
        .bind(customer.user.as_uuid())
        .execute(&mut *first)
        .await
        .unwrap();

        let second = stored.store.keep(
            customer,
            known(at_hour(started), vec![subscription("second")]),
        );
        let (second, ()) = tokio::join!(second, stored.commit_once_waited_for(first, 1));

        // Either way it saw the first, which it had waited for.
        let seen = match second.unwrap() {
            Kept::Replaced { before, .. } => before.unwrap(),
            Kept::Later(held) => held,
            kept => panic!("{kept:?}"),
        };
        assert_eq!(seen.started_at, at_hour(8));
        let held = stored.store.reading(customer.user).await.unwrap().unwrap();
        assert_eq!(held.started_at, stays);
        assert_eq!(held.subscriptions.len(), 1);
    }
}

// Many at once, with no order between them: the latest start wins, whole.
#[tokio::test]
async fn of_many_readings_at_once_the_latest_stays_whole() {
    let stored = Stored::start().await;
    let ana = stored.customer(1).await;
    let mut readings = tokio::task::JoinSet::new();
    for hour in [3, 6, 1, 5, 2, 4] {
        let store = stored.store.clone();
        readings.spawn(async move {
            let ids = (0..hour).map(|n| subscription(&format!("s{n}"))).collect();
            store.keep(ana, known(at_hour(hour), ids)).await
        });
    }
    while let Some(kept) = readings.join_next().await {
        kept.unwrap().unwrap();
    }

    let held = stored.store.reading(ana.user).await.unwrap().unwrap();

    assert_eq!(held.started_at, at_hour(6));
    assert_eq!(held.subscriptions.len(), 6);
}

#[tokio::test]
async fn a_purge_leaves_the_id_alone_and_a_person_without_one_leaves_none() {
    let stored = Stored::start().await;
    let ana = stored.customer(1).await;
    let bob = stored.user(2).await;
    let kept = known(at_hour(1), vec![subscription("a")]);
    stored.store.keep(ana, kept).await.unwrap();
    for user in [ana.user, bob] {
        stored.ask_deletion(user).await;
        assert!(matches!(stored.purge(user).await, Purge::Deleted { .. }));
    }

    assert_eq!(stored.count("billing_customers").await, "0");
    assert_eq!(stored.count("subscriptions").await, "0");
    let removals = RemovalRepository::new(&stored.pools);
    assert_eq!(removals.pending(None, 10).await.unwrap(), [ana.id]);
    // The whole row: a time in it would meet `completed_at` of the deletion, which names the person.
    let left = stored
        .container
        .psql("SELECT to_jsonb(removal) FROM barras.billing_removals removal");
    let id_alone = format!(r#"{{"customer_id": "{}"}}"#, ana.id.expose());
    assert_eq!(left, id_alone, "nothing says whose");
}

#[tokio::test]
async fn a_purge_that_does_not_delete_leaves_no_id_to_remove() {
    let stored = Stored::start().await;
    let ana = stored.customer(1).await;

    assert!(matches!(stored.purge(ana.user).await, Purge::NotDue));

    assert_eq!(stored.count("billing_removals").await, "0");
    assert_eq!(stored.count("billing_customers").await, "1");
}

/// A purge of the person in mid-air: it holds them and has deleted them, uncommitted.
async fn purging(pool: &PgPool, user: UserId) -> Transaction<'static, Postgres> {
    let mut purge = pool.begin().await.unwrap();
    for step in [
        "SELECT 1 FROM barras.users WHERE id = $1 FOR UPDATE",
        "DELETE FROM barras.users WHERE id = $1",
    ] {
        sqlx::query(step)
            .bind(user.as_uuid())
            .execute(&mut *purge)
            .await
            .unwrap();
    }
    purge
}

#[tokio::test]
async fn a_request_that_meets_a_purge_waits_and_finds_nobody() {
    let stored = Stored::start().await;
    let ana = stored.customer(1).await;
    let pool = PgPool::connect(stored.container.url()).await.unwrap();
    let purge = purging(&pool, ana.user).await;

    let (kept, id, ()) = tokio::join!(
        stored.store.keep(ana, known(at_hour(1), vec![])),
        stored
            .store
            .keep_customer(ana.user, customer_id(9), at_hour(1)),
        stored.commit_once_waited_for(purge, 2),
    );

    assert_eq!(kept.unwrap(), Kept::Gone);
    assert_eq!(id.unwrap_err().code(), "BILLING_UNAVAILABLE");
    assert_eq!(stored.count("billing_customers").await, "0");
}

#[tokio::test]
async fn a_job_passes_over_a_person_whom_a_purge_holds() {
    let stored = Stored::start().await;
    let ana = stored.customer(1).await;
    let pool = PgPool::connect(stored.container.url()).await.unwrap();
    let purge = purging(&pool, ana.user).await;

    let job = SubscriptionRepository::for_a_job(&stored.pools);
    let keeping = job.keep(ana, known(at_hour(1), vec![]));
    let kept = tokio::time::timeout(StdDuration::from_secs(2), keeping).await;

    assert_eq!(kept.expect("it did not wait").unwrap(), Kept::Gone);
    purge.rollback().await.unwrap();
}

// The reading holds the person first, so the purge finds them held, and its next run deletes them.
#[tokio::test]
async fn a_purge_passes_over_a_person_who_is_being_read() {
    let stored = Stored::start().await;
    let ana = stored.customer(1).await;
    stored.ask_deletion(ana.user).await;
    let pool = PgPool::connect(stored.container.url()).await.unwrap();
    let mut row = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM barras.billing_customers WHERE user_id = $1 FOR UPDATE")
        .bind(ana.user.as_uuid())
        .execute(&mut *row)
        .await
        .unwrap();
    let passed = async {
        // Once the reading waits for the row, it holds the person already.
        let mut watcher = stored.connect().await;
        loop {
            let waiting: i64 =
                sqlx::query_scalar("SELECT count(*) FROM pg_locks WHERE NOT granted")
                    .fetch_one(&mut watcher)
                    .await
                    .unwrap();
            if waiting > 0 {
                break;
            }
            tokio::time::sleep(StdDuration::from_millis(10)).await;
        }
        let passed = stored.purge(ana.user).await;
        row.commit().await.unwrap();
        passed
    };

    let (kept, passed) = tokio::time::timeout(StdDuration::from_secs(10), async {
        tokio::join!(stored.store.keep(ana, known(at_hour(1), vec![])), passed)
    })
    .await
    .unwrap();

    assert!(matches!(kept.unwrap(), Kept::Replaced { .. }));
    assert!(matches!(passed, Purge::Passed), "{passed:?}");
    assert!(matches!(
        stored.purge(ana.user).await,
        Purge::Deleted { .. }
    ));
    assert_eq!(stored.count("billing_removals").await, "1");
}

#[tokio::test]
async fn the_users_a_notice_find_whoever_is_ours() {
    let stored = Stored::start().await;
    let (ana, bob) = (stored.customer(1).await, stored.customer(2).await);
    stored.customer(3).await;

    let names = [customer_id(2), customer_id(9), customer_id(1)];

    assert_eq!(stored.store.named(&names).await.unwrap(), [ana, bob]);
    assert_eq!(stored.store.named(&[]).await.unwrap(), []);
}

#[tokio::test]
async fn the_pages_of_the_job_go_by_time_then_person_and_hold_nobody_else() {
    let stored = Stored::start().await;
    let ends = [(1, 30), (2, 20), (3, 30), (4, 99)];
    let mut due = Vec::new();
    for (n, hour) in ends {
        let customer = stored.customer(n).await;
        let ending = Subscription {
            ends_at: Some(at_hour(hour)),
            ..subscription("a")
        };
        let kept = known(at_hour(1), vec![ending]);
        stored.store.keep(customer, kept).await.unwrap();
        due.push(DueCustomer {
            customer,
            next_read_at: at_hour(hour),
        });
    }
    // Nothing asks for this one.
    let settled = stored.customer(5).await;
    let nothing = known(at_hour(1), vec![]);
    stored.store.keep(settled, nothing).await.unwrap();

    let first = stored.store.due(at_hour(30), None, 2).await.unwrap();
    let cursor = (first[1].next_read_at, first[1].customer.user);
    let rest = stored
        .store
        .due(at_hour(30), Some(cursor), 2)
        .await
        .unwrap();

    assert_eq!(first, [due[1], due[0]]);
    assert_eq!(rest, [due[2]]);
}

#[tokio::test]
async fn one_who_could_not_be_read_is_put_off_unless_a_reading_or_a_purge_came_first() {
    let stored = Stored::start().await;
    let job = SubscriptionRepository::for_a_job(&stored.pools);
    let endless = || Subscription {
        ends_at: None,
        ..subscription("a")
    };
    let (ana, bob) = (stored.customer(1).await, stored.customer(2).await);
    for customer in [ana, bob] {
        let kept = known(at_hour(1), vec![endless()]);
        stored.store.keep(customer, kept).await.unwrap();
    }
    let week = 7 * 24;
    let found = job.due(at_hour(1 + week), None, 9).await.unwrap();
    // A notice settles Bob while the job fails to read them.
    let settled = known(at_hour(2), vec![endless()]);
    stored.store.keep(bob, settled).await.unwrap();
    let pool = PgPool::connect(stored.container.url()).await.unwrap();
    let purge = purging(&pool, ana.user).await;

    let passing = job.postpone(found[0], at_hour(999));
    let passed = tokio::time::timeout(StdDuration::from_secs(2), passing).await;
    passed.expect("it did not wait").unwrap();
    purge.rollback().await.unwrap();
    for due in found {
        job.postpone(due, at_hour(3 + week)).await.unwrap();
    }

    let due = |customer, hour| DueCustomer {
        customer,
        next_read_at: at_hour(hour),
    };
    assert_eq!(
        job.due(at_hour(999), None, 9).await.unwrap(),
        [due(bob, 2 + week), due(ana, 3 + week)]
    );
}

// The use cases over the real store, with the fake's RevenueCat.
#[tokio::test]
async fn the_job_finds_a_lost_renewal_and_the_plan_follows() {
    let stored = Stored::start().await;
    let fakes = Fakes::default();
    let ana = stored.customer(1).await;
    let store = Arc::new(SubscriptionRepository::for_a_job(&stored.pools));
    let paid = subscription("a");
    let kept = known(at_hour(1), vec![paid.clone()]);
    store.keep(ana, kept).await.unwrap();
    let end = paid.ends_at.unwrap();
    let renewed = Subscription {
        ends_at: Some(end + Duration::days(30)),
        ..paid
    };
    fakes.revenuecat.know(ana.id, vec![renewed]);
    fakes.clock.set(end);
    let job = RenewSubscriptions {
        store: store.clone(),
        reader: barras_billing::application::CustomerReader {
            store: store.clone(),
            ..fakes.reader()
        },
        clock: fakes.clock.clone(),
    };

    let input = RenewSubscriptionsInput { stopped: &|| false };
    let report = job.execute(input).await.unwrap();

    assert_eq!((report.read, report.changed, report.failed), (1, 1, 0));
    let plan = GetPlan {
        store,
        clock: fakes.clock.clone(),
    };
    let plan = plan.execute(ana.user).await.unwrap();
    assert_eq!(plan.plan(), Plan::Pro);
    assert_eq!(plan.expires_at(), Some(end + Duration::days(31)));
}

#[tokio::test]
async fn a_notice_is_kept_once_and_forgotten_after_its_time() {
    let stored = Stored::start().await;
    let notices = NoticeRepository::new(&stored.pools);
    let id = NoticeId::parse("n-1").unwrap();
    let kind = NoticeKind::parse("RENEWAL").unwrap();
    assert!(!notices.is_handled(&id).await.unwrap());

    notices.keep(&id, &kind, at_hour(1)).await.unwrap();
    notices.keep(&id, &kind, at_hour(2)).await.unwrap();

    assert!(notices.is_handled(&id).await.unwrap());
    assert_eq!(notices.prune(at_hour(1)).await.unwrap(), 0);
    let after = at_hour(1) + Duration::SECOND;
    assert_eq!(notices.prune(after).await.unwrap(), 1, "the first stayed");
    assert!(!notices.is_handled(&id).await.unwrap());
}

#[tokio::test]
async fn the_removals_come_in_pages_and_one_forgotten_twice_is_no_error() {
    let stored = Stored::start().await;
    let removals = RemovalRepository::new(&stored.pools);
    for n in [3, 1, 2] {
        sqlx::query("INSERT INTO barras.billing_removals (customer_id) VALUES ($1)")
            .bind(customer_id(n).expose())
            .execute(&mut stored.connect().await)
            .await
            .unwrap();
    }

    let first = removals.pending(None, 2).await.unwrap();
    let rest = removals.pending(Some(first[1]), 2).await.unwrap();
    for _ in 0..2 {
        removals.forget(customer_id(1)).await.unwrap();
    }

    assert_eq!(first, [customer_id(1), customer_id(2)]);
    assert_eq!(rest, [customer_id(3)]);
    let left = removals.pending(None, 9).await.unwrap();
    assert_eq!(left, [customer_id(2), customer_id(3)]);
}

#[tokio::test]
async fn an_outage_is_unavailable_everywhere() {
    let url = format!(
        "postgres://barras:barras@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(8).unwrap());
    let store = SubscriptionRepository::new(&pools);
    let notices = NoticeRepository::new(&pools);
    let removals = RemovalRepository::new(&pools);
    let user = UserId::generate();
    let ana = Customer {
        user,
        id: customer_id(1),
    };
    let id = NoticeId::parse("n-1").unwrap();
    let kind = NoticeKind::parse("RENEWAL").unwrap();
    let names = [ana.id];
    let users = [user];

    let (a, many, b, c, d, e, f) = tokio::join!(
        store.reading(user),
        store.readings(&users),
        store.customer(user),
        store.keep_customer(user, ana.id, at_hour(0)),
        store.named(&names),
        store.keep(ana, known(at_hour(0), vec![])),
        store.due(at_hour(0), None, 1),
    );
    let due = DueCustomer {
        customer: ana,
        next_read_at: at_hour(0),
    };
    let (g, h, i, j, k, l) = tokio::join!(
        notices.is_handled(&id),
        notices.keep(&id, &kind, at_hour(0)),
        notices.prune(at_hour(0)),
        removals.pending(None, 1),
        removals.forget(ana.id),
        store.postpone(due, at_hour(1)),
    );

    let failures = [
        a.err(),
        many.err(),
        b.err(),
        c.err(),
        d.err(),
        e.err(),
        f.err(),
        g.err(),
        h.err(),
        i.err(),
        j.err(),
        k.err(),
        l.err(),
    ];
    for failure in failures {
        assert_eq!(failure.unwrap().code(), "BILLING_UNAVAILABLE");
    }
}
