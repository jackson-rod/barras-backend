//! `SubscriptionStore` on `barras.billing_customers` and `barras.subscriptions` (BAR-54 plan R4, R5).

use std::collections::HashMap;

use async_trait::async_trait;
use barras_billing::domain::customer::{Customer, CustomerId};
use barras_billing::domain::errors::BillingError;
use barras_billing::domain::external_text::SubscriptionId;
use barras_billing::domain::management_link::ManagementLink;
use barras_billing::domain::reading::{self, Decision, NewReading, Reading};
use barras_billing::domain::subscription::Subscription;
use barras_billing::ports::{DueCursor, DueCustomer, Kept, SubscriptionStore};
use barras_kernel::UserId;
use barras_kernel::fixed_code::{self, FixedCode};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{StoreError, customer_id, database};
use crate::Pools;
use crate::person_lock::{hold_person, hold_person_unless_purged};

const CUSTOMERS: &str = "billing_customers";
const SUBSCRIPTIONS: &str = "subscriptions";

/// What a reading's step does about a person whom a purge holds.
#[derive(Debug, Clone, Copy)]
enum Purged {
    /// A request serves one person, so it waits for the purge to end.
    Wait,
    /// A job serves everyone, so it passes over them (ADR-0045).
    PassOver,
}

/// The customers, and what the last reading of each said.
#[derive(Debug, Clone)]
pub struct SubscriptionRepository {
    pool: PgPool,
    purged: Purged,
}

impl SubscriptionRepository {
    /// For the requests of `barras-api`.
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
            purged: Purged::Wait,
        }
    }

    /// For a job, whose `keep` answers `Gone` for a person whom a purge holds.
    pub fn for_a_job(pools: &Pools) -> Self {
        Self {
            purged: Purged::PassOver,
            ..Self::new(pools)
        }
    }

    async fn hold(
        &self,
        connection: &mut PgConnection,
        user: UserId,
    ) -> Result<bool, BillingError> {
        match self.purged {
            Purged::Wait => hold_person(connection, user).await,
            Purged::PassOver => hold_person_unless_purged(connection, user).await,
        }
        .map_err(database)
    }
}

#[async_trait]
impl SubscriptionStore for SubscriptionRepository {
    async fn reading(&self, user: UserId) -> Result<Option<Reading>, BillingError> {
        let mut connection = self.pool.acquire().await.map_err(database)?;
        held_reading(&mut connection, user).await
    }

    async fn readings(&self, users: &[UserId]) -> Result<HashMap<UserId, Reading>, BillingError> {
        let mut connection = self.pool.acquire().await.map_err(database)?;
        let held = held_readings(&mut connection, users).await?;
        let asked = held.len();
        let readings: HashMap<_, _> = held
            .into_iter()
            .filter_map(|(user, reading)| Some((user, reading?)))
            .collect();
        if readings.len() < asked {
            // How many, never who.
            tracing::warn!(
                count = asked - readings.len(),
                "the subscriptions of some people could not be read"
            );
        }
        Ok(readings)
    }

    async fn customer(&self, user: UserId) -> Result<Option<Customer>, BillingError> {
        let id = sqlx::query_scalar!(
            "SELECT customer_id FROM barras.billing_customers WHERE user_id = $1",
            user.as_uuid(),
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(database)?;
        id.map(|id| to_customer(user.as_uuid(), id)).transpose()
    }

    async fn keep_customer(
        &self,
        user: UserId,
        drawn: CustomerId,
        now: OffsetDateTime,
    ) -> Result<CustomerId, BillingError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        if !self.hold(&mut transaction, user).await? {
            return Err(StoreError::PersonGone.into());
        }
        // An insert waits for another of the same person to commit, then writes nothing.
        sqlx::query!(
            "INSERT INTO barras.billing_customers (user_id, customer_id, created_at)
             VALUES ($1, $2, $3)
             ON CONFLICT (user_id) DO NOTHING",
            user.as_uuid(),
            drawn.expose(),
            now,
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        let kept = sqlx::query_scalar!(
            "SELECT customer_id FROM barras.billing_customers WHERE user_id = $1",
            user.as_uuid(),
        )
        .fetch_one(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)?;
        Ok(customer_id(kept, CUSTOMERS)?)
    }

    async fn named(&self, names: &[CustomerId]) -> Result<Vec<Customer>, BillingError> {
        let names: Vec<Uuid> = names.iter().map(CustomerId::expose).collect();
        let rows = sqlx::query!(
            "SELECT user_id, customer_id FROM barras.billing_customers
             WHERE customer_id = ANY($1)
             ORDER BY user_id",
            &names,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| to_customer(row.user_id, row.customer_id))
            .collect()
    }

    async fn keep(&self, customer: Customer, new: NewReading) -> Result<Kept, BillingError> {
        let user = customer.user;
        let new = NewReading {
            started_at: whole_microseconds(new.started_at),
            ..new
        };
        let mut transaction = self.pool.begin().await.map_err(database)?;
        if !self.hold(&mut transaction, user).await? {
            return Ok(Kept::Gone);
        }
        let locked = sqlx::query_scalar!(
            "SELECT user_id FROM barras.billing_customers
             WHERE user_id = $1 AND customer_id = $2
             FOR UPDATE",
            user.as_uuid(),
            customer.id.expose(),
        )
        .fetch_optional(&mut *transaction)
        .await
        .map_err(database)?;
        if locked.is_none() {
            return Ok(Kept::Gone);
        }
        // A statement of its own, after the lock: it sees what the reading waited for has written.
        let before = held_reading(&mut transaction, user).await?;
        match (reading::decide(before.as_ref(), new), before) {
            (
                Decision::Replace {
                    reading: after,
                    next_read_at,
                },
                before,
            ) => {
                replace(&mut transaction, user, &after, next_read_at)
                    .await
                    .map_err(database)?;
                transaction.commit().await.map_err(database)?;
                Ok(Kept::Replaced { before, after })
            }
            (Decision::KeepLater, Some(later)) => Ok(Kept::Later(later)),
            (Decision::KeepLater | Decision::Refuse, _) => Ok(Kept::Refused),
        }
    }

    async fn due(
        &self,
        now: OffsetDateTime,
        after: Option<DueCursor>,
        limit: u16,
    ) -> Result<Vec<DueCustomer>, BillingError> {
        let (after_time, after_user) = after.unzip();
        let rows = sqlx::query!(
            r#"SELECT user_id, customer_id, next_read_at AS "next_read_at!"
               FROM barras.billing_customers
               WHERE next_read_at <= $1
                 AND ($2::timestamptz IS NULL OR (next_read_at, user_id) > ($2, $3::uuid))
               ORDER BY next_read_at, user_id
               LIMIT $4"#,
            now,
            after_time,
            after_user.map(|user| user.as_uuid()),
            i64::from(limit),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| {
                Ok(DueCustomer {
                    customer: to_customer(row.user_id, row.customer_id)?,
                    next_read_at: row.next_read_at,
                })
            })
            .collect()
    }

    async fn postpone(&self, due: DueCustomer, until: OffsetDateTime) -> Result<(), BillingError> {
        let user = due.customer.user;
        let mut transaction = self.pool.begin().await.map_err(database)?;
        if !self.hold(&mut transaction, user).await? {
            return Ok(());
        }
        // The time `due` answered: a reading kept since has set another, which stays.
        sqlx::query!(
            "UPDATE barras.billing_customers SET next_read_at = $4
             WHERE user_id = $1 AND customer_id = $2 AND next_read_at = $3",
            user.as_uuid(),
            due.customer.id.expose(),
            due.next_read_at,
            until,
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)
    }
}

fn to_customer(user: Uuid, id: Uuid) -> Result<Customer, BillingError> {
    Ok(Customer {
        user: UserId::from_uuid(user),
        id: customer_id(id, CUSTOMERS)?,
    })
}

/// `at` as a `timestamptz` keeps it, so that a reading answered now equals the one read back.
fn whole_microseconds(at: OffsetDateTime) -> OffsetDateTime {
    let nanoseconds = i64::from(at.nanosecond() % 1_000);
    at - time::Duration::nanoseconds(nanoseconds)
}

/// The last reading of `user`, whole while another is being written.
async fn held_reading(
    connection: &mut PgConnection,
    user: UserId,
) -> Result<Option<Reading>, BillingError> {
    let held = held_readings(connection, &[user]).await?.remove(&user);
    let unreadable = StoreError::Unreadable {
        table: SUBSCRIPTIONS,
    };
    Ok(held.map(|reading| reading.ok_or(unreadable)).transpose()?)
}

/// The last reading of each of `users` that has one, `None` when it cannot be read, in one query, so
/// that each is whole while another is being written.
async fn held_readings(
    connection: &mut PgConnection,
    users: &[UserId],
) -> Result<HashMap<UserId, Option<Reading>>, BillingError> {
    let users: Vec<Uuid> = users.iter().map(UserId::as_uuid).collect();
    let rows = sqlx::query_as!(
        ReadingRow,
        r#"SELECT c.user_id, c.read_at AS "read_at!", s.subscription_id AS "subscription_id?",
                  s.gives_access AS "gives_access?", s.ends_at, s.renews AS "renews?",
                  s.state AS "state?", s.store AS "store?", s.environment AS "environment?",
                  s.management_link
           FROM barras.billing_customers c
           LEFT JOIN barras.subscriptions s ON s.user_id = c.user_id
           WHERE c.user_id = ANY($1) AND c.read_at IS NOT NULL
           ORDER BY c.user_id, s.subscription_id"#,
        &users,
    )
    .fetch_all(connection)
    .await
    .map_err(database)?;
    Ok(to_readings(rows))
}

async fn replace(
    connection: &mut PgConnection,
    user: UserId,
    reading: &Reading,
    next_read_at: Option<OffsetDateTime>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "DELETE FROM barras.subscriptions WHERE user_id = $1",
        user.as_uuid(),
    )
    .execute(&mut *connection)
    .await?;
    let columns = Columns::of(&reading.subscriptions);
    sqlx::query!(
        "INSERT INTO barras.subscriptions
             (user_id, subscription_id, gives_access, ends_at, renews, state, store, environment,
              management_link)
         SELECT $1, given.*
         FROM UNNEST($2::text[], $3::boolean[], $4::timestamptz[], $5::boolean[], $6::text[],
                     $7::text[], $8::text[], $9::text[]) AS given",
        user.as_uuid(),
        &columns.ids,
        &columns.gives_access,
        &columns.ends_at as &[Option<OffsetDateTime>],
        &columns.renews,
        &columns.states,
        &columns.stores,
        &columns.environments,
        &columns.management_links as &[Option<String>],
    )
    .execute(&mut *connection)
    .await?;
    sqlx::query!(
        "UPDATE barras.billing_customers SET read_at = $2, next_read_at = $3 WHERE user_id = $1",
        user.as_uuid(),
        reading.started_at,
        next_read_at,
    )
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// The subscriptions of a reading, one array for each column.
#[derive(Default)]
struct Columns {
    ids: Vec<String>,
    gives_access: Vec<bool>,
    ends_at: Vec<Option<OffsetDateTime>>,
    renews: Vec<bool>,
    states: Vec<String>,
    stores: Vec<String>,
    environments: Vec<String>,
    management_links: Vec<Option<String>>,
}

impl Columns {
    fn of(subscriptions: &[Subscription]) -> Self {
        let mut columns = Self::default();
        for subscription in subscriptions {
            columns.ids.push(subscription.id.as_str().to_owned());
            columns.gives_access.push(subscription.gives_access);
            columns.ends_at.push(subscription.ends_at);
            columns.renews.push(subscription.renews);
            columns.states.push(subscription.state.code().to_owned());
            columns.stores.push(subscription.store.code().to_owned());
            columns
                .environments
                .push(subscription.environment.code().to_owned());
            let link = subscription.management_link.as_ref();
            columns
                .management_links
                .push(link.map(|link| link.as_str().to_owned()));
        }
        columns
    }
}

/// A customer read, beside one of their subscriptions, or beside nulls when they have none.
struct ReadingRow {
    user_id: Uuid,
    read_at: OffsetDateTime,
    subscription_id: Option<String>,
    gives_access: Option<bool>,
    ends_at: Option<OffsetDateTime>,
    renews: Option<bool>,
    state: Option<String>,
    store: Option<String>,
    environment: Option<String>,
    management_link: Option<String>,
}

/// The reading the rows of each customer hold; `None` for a customer one of whose rows cannot be read.
/// Somebody never read has no row.
fn to_readings(rows: Vec<ReadingRow>) -> HashMap<UserId, Option<Reading>> {
    let mut readings = HashMap::new();
    for row in rows {
        let held = readings
            .entry(UserId::from_uuid(row.user_id))
            .or_insert(Some(Reading {
                started_at: row.read_at,
                subscriptions: Vec::new(),
            }));
        if row.subscription_id.is_none() {
            continue;
        }
        let subscription = to_subscription(row);
        *held = held.take().zip(subscription).map(|(mut reading, one)| {
            reading.subscriptions.push(one);
            reading
        });
    }
    readings
}

fn to_subscription(row: ReadingRow) -> Option<Subscription> {
    let management_link = match row.management_link {
        Some(link) => Some(ManagementLink::parse(&link).ok()?),
        None => None,
    };
    Some(Subscription {
        id: SubscriptionId::parse(&row.subscription_id?).ok()?,
        gives_access: row.gives_access?,
        ends_at: row.ends_at,
        renews: row.renews?,
        state: code(row.state)?,
        store: code(row.store)?,
        environment: code(row.environment)?,
        management_link,
    })
}

fn code<T: FixedCode>(text: Option<String>) -> Option<T> {
    fixed_code::read(&text?).ok()
}

#[cfg(test)]
mod tests {
    use barras_billing::domain::subscription::{PurchaseEnvironment, Store, SubscriptionState};
    use barras_billing::testing::{at_hour, subscription};

    use super::*;

    /// The rows a query answers for `reading` of `user`, from the columns its write binds.
    fn rows_of(user: UserId, reading: &Reading) -> Vec<ReadingRow> {
        let columns = Columns::of(&reading.subscriptions);
        (0..columns.ids.len())
            .map(|at| ReadingRow {
                user_id: user.as_uuid(),
                read_at: reading.started_at,
                subscription_id: Some(columns.ids[at].clone()),
                gives_access: Some(columns.gives_access[at]),
                ends_at: columns.ends_at[at],
                renews: Some(columns.renews[at]),
                state: Some(columns.states[at].clone()),
                store: Some(columns.stores[at].clone()),
                environment: Some(columns.environments[at].clone()),
                management_link: columns.management_links[at].clone(),
            })
            .collect()
    }

    fn two() -> Reading {
        Reading {
            started_at: at_hour(1),
            subscriptions: vec![
                subscription("a"),
                Subscription {
                    gives_access: false,
                    ends_at: None,
                    renews: false,
                    state: SubscriptionState::Unknown,
                    store: Store::PlayStore,
                    environment: PurchaseEnvironment::Test,
                    management_link: None,
                    ..subscription("b")
                },
            ],
        }
    }

    #[test]
    fn each_person_s_reading_round_trips_through_its_columns_and_rows() {
        let [one, other] = [UserId::generate(), UserId::generate()];
        let single = Reading {
            started_at: at_hour(2),
            subscriptions: vec![subscription("c")],
        };
        let mut rows = rows_of(one, &two());
        rows.extend(rows_of(other, &single));

        let read = to_readings(rows);

        let expected = HashMap::from([(one, Some(two())), (other, Some(single))]);
        assert_eq!(read, expected);
        assert_eq!(to_readings(Vec::new()), HashMap::new());
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_leaves_its_person_alone_unreadable() {
        let spoil: [fn(&mut ReadingRow); 6] = [
            |row| row.subscription_id = Some(String::new()),
            |row| row.state = Some("new".to_owned()),
            |row| row.store = Some("new".to_owned()),
            |row| row.environment = Some("new".to_owned()),
            |row| row.management_link = Some("http://a.test".to_owned()),
            |row| row.gives_access = None,
        ];
        for spoil in spoil {
            // The first of the two, so that the readable one after it does not hide it.
            let [spoiled, other] = [UserId::generate(), UserId::generate()];
            let mut rows = rows_of(spoiled, &two());
            spoil(&mut rows[0]);
            rows.extend(rows_of(other, &two()));

            let expected = HashMap::from([(spoiled, None), (other, Some(two()))]);
            assert_eq!(to_readings(rows), expected);
        }
    }

    #[test]
    fn a_time_is_cut_to_the_microsecond_as_postgres_keeps_it() {
        let at = at_hour(1) + time::Duration::nanoseconds(1_999);

        assert_eq!(
            whole_microseconds(at),
            at_hour(1) + time::Duration::microseconds(1)
        );
    }
}
