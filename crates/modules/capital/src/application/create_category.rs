//! `CreateCategory`: a category of the signed-in person's own (BAR-43 spec §3.4).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::category::{Category, CategoryId, NewCategory};
use crate::domain::errors::CapitalError;
use crate::domain::name::Name;
use crate::domain::transaction_kind::TransactionKind;
use crate::ports::CategoryStore;

/// The category to create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateCategoryInput {
    pub user: UserId,
    pub kind: TransactionKind,
    pub name: Name,
}

/// Creates a category under a new id, unless the person holds the most they may, active or in all,
/// or an active one of that kind and name, and answers it.
pub struct CreateCategory {
    pub categories: Arc<dyn CategoryStore>,
    pub clock: Arc<dyn Clock>,
}

impl CreateCategory {
    pub async fn execute(&self, input: CreateCategoryInput) -> Result<Category, CapitalError> {
        let new = NewCategory {
            id: CategoryId::generate(),
            kind: input.kind,
            name: input.name,
        };
        self.categories
            .create(input.user, new, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::application::tests::{
        add, assert_code, assert_unavailable, category, name, own_of, retire,
    };
    use crate::domain::limits::{CATEGORY_LIMIT, CATEGORY_TOTAL_LIMIT};
    use crate::domain::transaction_kind::TransactionKind::{Expense, Income};
    use crate::testing::Fakes;

    /// Fills the person's own categories, and answers the last one's id.
    async fn fill(fakes: &Fakes, user: UserId) -> CategoryId {
        let mut last = None;
        for n in 0..CATEGORY_LIMIT {
            let kind = if n % 2 == 0 { Income } else { Expense };
            last = Some(add(fakes, category(user, kind, &format!("Categoría {n}"))).await);
        }
        last.unwrap().id
    }

    #[tokio::test]
    async fn the_category_is_created_at_the_clock_s_time_and_listed() {
        let fakes = Fakes::default();
        fakes.clock.advance(Duration::minutes(5));
        let user = UserId::generate();

        let created = add(&fakes, category(user, Expense, "Mascotas")).await;

        let at = OffsetDateTime::UNIX_EPOCH + Duration::minutes(5);
        assert_eq!(created.kind, Expense);
        assert_eq!(created.name, name("Mascotas"));
        assert_eq!((created.created_at, created.updated_at), (at, at));
        assert_eq!(own_of(&fakes, user).await, [created]);
    }

    #[tokio::test]
    async fn a_name_an_active_one_of_the_kind_has_in_any_case_is_taken() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let kept = add(&fakes, category(user, Expense, "Café")).await;

        for taken in ["Café", "CAFÉ", " café "] {
            let refused = fakes.create_category();
            let refused = refused.execute(category(user, Expense, taken)).await;
            assert_code(refused, CapitalError::CATEGORY_NAME_TAKEN);
        }

        assert_eq!(own_of(&fakes, user).await, [kept]);
    }

    #[tokio::test]
    async fn a_name_is_free_in_the_other_kind_and_for_another_person() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        add(&fakes, category(user, Expense, "Arriendo")).await;

        add(&fakes, category(user, Income, "Arriendo")).await;
        add(&fakes, category(UserId::generate(), Expense, "Arriendo")).await;
    }

    #[tokio::test]
    async fn an_archived_category_frees_its_name() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let archived = add(&fakes, category(user, Expense, "Mascotas")).await;
        retire(&fakes, user, archived.id).await;

        let created = add(&fakes, category(user, Expense, "mascotas")).await;

        assert_ne!(created.id, archived.id);
    }

    #[tokio::test]
    async fn the_31st_active_category_is_refused_whatever_its_name() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fill(&fakes, user).await;

        for name in ["Otra", "Categoría 1"] {
            let refused = fakes.create_category();
            let refused = refused.execute(category(user, Expense, name)).await;
            assert_code(refused, CapitalError::CATEGORY_LIMIT_REACHED);
        }

        add(&fakes, category(UserId::generate(), Expense, "Otra")).await;
    }

    #[tokio::test]
    async fn an_archived_category_leaves_room_for_another() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let last = fill(&fakes, user).await;
        retire(&fakes, user, last).await;

        add(&fakes, category(user, Expense, "Otra")).await;

        assert_eq!(own_of(&fakes, user).await.len(), CATEGORY_LIMIT + 1);
    }

    #[tokio::test]
    async fn the_201st_category_is_refused_though_every_other_is_archived() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        for n in 0..CATEGORY_TOTAL_LIMIT {
            let made = add(&fakes, category(user, Expense, &format!("Categoría {n}"))).await;
            retire(&fakes, user, made.id).await;
        }

        let refused = fakes.create_category();
        let refused = refused.execute(category(user, Expense, "Otra")).await;

        assert_code(refused, CapitalError::CATEGORY_LIMIT_REACHED);
        assert_eq!(own_of(&fakes, user).await.len(), CATEGORY_TOTAL_LIMIT);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.categories.outage.set(true);
        let input = category(UserId::generate(), Expense, "Mascotas");
        assert_unavailable(fakes.create_category().execute(input).await);
    }
}
