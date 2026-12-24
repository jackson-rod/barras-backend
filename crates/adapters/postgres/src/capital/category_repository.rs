//! The categories a person made, in `barras.categories` (BAR-43 spec §3.4, §3.15). Every
//! statement names the person's id beside the category's, so that no person reaches another's,
//! and every time it writes is the one the use case's clock gave. A create and a rename each hold
//! the person's lock, so that two writes at once cannot both take a name. Whether one is taken they
//! ask in a way that the unique index has nothing to refuse, since Postgres writes a refusal to its
//! own log with the name in it; the index stays as the last guard.

use async_trait::async_trait;
use barras_capital::domain::category::{Category, CategoryId, NewCategory};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::limits;
use barras_capital::domain::name::Name;
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_capital::ports::CategoryStore;
use barras_kernel::UserId;
use barras_kernel::fixed_code::{self, FixedCode};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{StoreError, database};
use crate::Pools;
use crate::person_lock::{Namespace, lock_person};

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "categories";

/// The unique index of the names of a person's active categories of a kind, as Postgres names it
/// in a refusal.
const ACTIVE_NAME_KEY: &str = "categories_active_name_key";

/// The person's own categories, on the primary pool.
#[derive(Debug, Clone)]
pub struct CapitalCategoryRepository {
    pool: PgPool,
}

impl CapitalCategoryRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl CategoryStore for CapitalCategoryRepository {
    async fn list(&self, user: UserId) -> Result<Vec<Category>, CapitalError> {
        let rows = sqlx::query_as!(
            CategoryRow,
            "SELECT id, kind, name, archived_at, created_at, updated_at \
             FROM barras.categories \
             WHERE user_id = $1 \
             ORDER BY created_at, id",
            user.as_uuid(),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter().map(Category::try_from).collect()
    }

    async fn create(
        &self,
        user: UserId,
        new: NewCategory,
        at: OffsetDateTime,
    ) -> Result<Category, CapitalError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        // Two creates of one person at once would each count the categories before the other's
        // insert, and both pass at 29: under the person's lock the second waits, then counts 30.
        lock_person(&mut transaction, Namespace::Categories, user)
            .await
            .map_err(database)?;
        let made = sqlx::query!(
            r#"SELECT count(*) FILTER (WHERE archived_at IS NULL) AS "active!",
                      count(*) AS "all!"
               FROM barras.categories
               WHERE user_id = $1"#,
            user.as_uuid(),
        )
        .fetch_one(&mut *transaction)
        .await
        .map_err(database)?;
        let count =
            |rows: i64| usize::try_from(rows).map_err(|_| StoreError::Unreadable { table: TABLE });
        // A person at a limit is refused here, and the dropped transaction has written nothing.
        limits::may_add_category(count(made.active)?, count(made.all)?)?;
        let row = CategoryRow::from(new.open(at));
        let stored = sqlx::query_as!(
            CategoryRow,
            "INSERT INTO barras.categories \
                 (id, user_id, kind, name, archived_at, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (user_id, kind, lower(name COLLATE pg_catalog.pg_unicode_fast)) \
                 WHERE archived_at IS NULL DO NOTHING \
             RETURNING id, kind, name, archived_at, created_at, updated_at",
            row.id,
            user.as_uuid(),
            row.kind,
            row.name,
            row.archived_at,
            row.created_at,
            row.updated_at,
        )
        .fetch_optional(&mut *transaction)
        .await
        .map_err(refused_name)?
        .ok_or(CapitalError::CategoryNameTaken)?;
        transaction.commit().await.map_err(database)?;
        // The row as stored, so that the answer is what the next list reads.
        Category::try_from(stored)
    }

    async fn rename(
        &self,
        user: UserId,
        id: CategoryId,
        name: Name,
        at: OffsetDateTime,
    ) -> Result<Category, CapitalError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        lock_person(&mut transaction, Namespace::Categories, user)
            .await
            .map_err(database)?;
        // By the expression of the unique index. A category that is not an active one of the
        // person's finds nothing here, and nothing to update below.
        let taken = sqlx::query_scalar!(
            r#"SELECT EXISTS (
                   SELECT 1
                   FROM barras.categories renamed
                   JOIN barras.categories other
                       ON other.user_id = renamed.user_id AND other.kind = renamed.kind
                   WHERE renamed.id = $1 AND renamed.user_id = $2
                     AND renamed.archived_at IS NULL
                     AND other.id <> renamed.id AND other.archived_at IS NULL
                     AND lower(other.name COLLATE pg_catalog.pg_unicode_fast)
                         = lower($3::text COLLATE pg_catalog.pg_unicode_fast)
               ) AS "taken!""#,
            id.as_uuid(),
            user.as_uuid(),
            name.as_str(),
        )
        .fetch_one(&mut *transaction)
        .await
        .map_err(database)?;
        if taken {
            return Err(CapitalError::CategoryNameTaken);
        }
        let renamed = sqlx::query_as!(
            CategoryRow,
            "UPDATE barras.categories SET name = $3, updated_at = $4 \
             WHERE id = $1 AND user_id = $2 AND archived_at IS NULL \
             RETURNING id, kind, name, archived_at, created_at, updated_at",
            id.as_uuid(),
            user.as_uuid(),
            name.as_str(),
            at,
        )
        .fetch_optional(&mut *transaction)
        .await
        .map_err(refused_name)?;
        let renamed = renamed.ok_or(CapitalError::CategoryNotFound)?;
        transaction.commit().await.map_err(database)?;
        Category::try_from(renamed)
    }

    // The update locks the row itself: it waits for a transaction that holds the category
    // `FOR SHARE`, and one that comes later waits for it, then finds the category archived.
    async fn archive(
        &self,
        user: UserId,
        id: CategoryId,
        at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        let archived = sqlx::query!(
            "UPDATE barras.categories SET archived_at = $3 \
             WHERE id = $1 AND user_id = $2 AND archived_at IS NULL",
            id.as_uuid(),
            user.as_uuid(),
            at,
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        if archived.rows_affected() == 0 {
            return Err(CapitalError::CategoryNotFound);
        }
        Ok(())
    }
}

/// A name another active category of the kind has is the one refusal of a write that is not an
/// outage. Both writes ask first, so only one that skips the person's lock brings it here.
fn refused_name(error: sqlx::Error) -> CapitalError {
    let constraint = error
        .as_database_error()
        .and_then(|refusal| refusal.constraint());
    if constraint == Some(ACTIVE_NAME_KEY) {
        CapitalError::CategoryNameTaken
    } else {
        database(error)
    }
}

/// A row of `barras.categories`, without its person, whom every statement names.
struct CategoryRow {
    id: Uuid,
    kind: String,
    name: String,
    archived_at: Option<OffsetDateTime>,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

impl From<Category> for CategoryRow {
    fn from(category: Category) -> Self {
        Self {
            id: category.id.as_uuid(),
            kind: category.kind.code().to_owned(),
            name: category.name.as_str().to_owned(),
            archived_at: category.archived_at,
            created_at: category.created_at,
            updated_at: category.updated_at,
        }
    }
}

impl TryFrom<CategoryRow> for Category {
    type Error = CapitalError;

    fn try_from(row: CategoryRow) -> Result<Self, Self::Error> {
        let unreadable = || StoreError::Unreadable { table: TABLE };
        Ok(Self {
            id: CategoryId::from_uuid(row.id),
            kind: fixed_code::read::<TransactionKind>(&row.kind).map_err(|_| unreadable())?,
            name: Name::parse(&row.name).map_err(|_| unreadable())?,
            archived_at: row.archived_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::Duration;

    use super::*;

    fn category(kind: TransactionKind, archived_at: Option<OffsetDateTime>) -> Category {
        Category {
            id: CategoryId::generate(),
            kind,
            name: Name::parse("Mascotas").unwrap(),
            archived_at,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH + Duration::minutes(5),
        }
    }

    #[test]
    fn a_category_of_every_kind_active_or_archived_round_trips_through_its_row() {
        let archived = Some(OffsetDateTime::UNIX_EPOCH + Duration::minutes(9));
        for (kind, code, archived_at) in [
            (TransactionKind::Income, "income", None),
            (TransactionKind::Expense, "expense", archived),
        ] {
            let category = category(kind, archived_at);
            let row = CategoryRow::from(category.clone());
            assert_eq!((row.kind.as_str(), row.name.as_str()), (code, "Mascotas"));
            assert_eq!(Category::try_from(row).unwrap(), category);
        }
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut CategoryRow); 2] = [
            |row| row.kind = "transfer".to_owned(),
            |row| row.name = "ñ".repeat(65),
        ];
        for breaks in broken {
            let mut row = CategoryRow::from(category(TransactionKind::Expense, None));
            breaks(&mut row);
            let error = Category::try_from(row).unwrap_err();
            assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            assert_eq!(
                cause.as_deref(),
                Some("a row of barras.categories cannot be read")
            );
        }
    }

    #[test]
    fn a_failure_that_names_no_constraint_is_an_outage() {
        let error = refused_name(sqlx::Error::PoolTimedOut);
        assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
    }
}
