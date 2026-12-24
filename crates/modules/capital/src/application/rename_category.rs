//! `RenameCategory`: the name of a category of the person's own (BAR-43 spec §3.4).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::category::{Category, CategoryId};
use crate::domain::errors::CapitalError;
use crate::domain::name::Name;
use crate::ports::CategoryStore;

/// The category and its new name. Its kind never changes, so the input has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameCategoryInput {
    pub user: UserId,
    pub id: CategoryId,
    pub name: Name,
}

/// Renames an active category of the person's, unless another active one of its kind has the name,
/// and answers it.
pub struct RenameCategory {
    pub categories: Arc<dyn CategoryStore>,
    pub clock: Arc<dyn Clock>,
}

impl RenameCategory {
    pub async fn execute(&self, input: RenameCategoryInput) -> Result<Category, CapitalError> {
        self.categories
            .rename(input.user, input.id, input.name, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::application::tests::{
        add, assert_code, assert_unavailable, categories_out_of_reach, category, name, own_of,
        retire,
    };
    use crate::domain::transaction_kind::TransactionKind::{Expense, Income};
    use crate::testing::Fakes;

    fn to(user: UserId, id: CategoryId, text: &str) -> RenameCategoryInput {
        RenameCategoryInput {
            user,
            id,
            name: name(text),
        }
    }

    #[tokio::test]
    async fn the_category_takes_the_name_at_the_clock_s_time_and_keeps_the_rest() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let created = add(&fakes, category(user, Income, "Arriendos")).await;
        fakes.clock.advance(Duration::minutes(3));

        let input = to(user, created.id, "Alquileres");
        let renamed = fakes.rename_category().execute(input).await.unwrap();

        let expected = Category {
            name: name("Alquileres"),
            updated_at: OffsetDateTime::UNIX_EPOCH + Duration::minutes(3),
            ..created
        };
        assert_eq!(renamed, expected);
        assert_eq!(own_of(&fakes, user).await, [expected]);
    }

    #[tokio::test]
    async fn a_name_another_active_one_of_the_kind_has_is_taken_and_nothing_changes() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let created = add(&fakes, category(user, Expense, "Mascotas")).await;
        let other = add(&fakes, category(user, Expense, "Regalos")).await;
        let before = own_of(&fakes, user).await;

        let input = to(user, other.id, "MASCOTAS");
        let refused = fakes.rename_category().execute(input).await;

        assert_code(refused, CapitalError::CATEGORY_NAME_TAKEN);
        assert_eq!(own_of(&fakes, user).await, before);
        retire(&fakes, user, created.id).await;
        let input = to(user, other.id, "MASCOTAS");
        fakes.rename_category().execute(input).await.unwrap();
    }

    #[tokio::test]
    async fn a_category_takes_its_own_name_in_another_case() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let created = add(&fakes, category(user, Expense, "mascotas")).await;

        let input = to(user, created.id, "Mascotas");
        let renamed = fakes.rename_category().execute(input).await.unwrap();

        assert_eq!(renamed.name, name("Mascotas"));
    }

    #[tokio::test]
    async fn a_category_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, id) in categories_out_of_reach(&fakes).await {
            let renamed = fakes.rename_category().execute(to(user, id, "Mía")).await;
            assert_code(renamed, CapitalError::CATEGORY_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.categories.outage.set(true);
        let input = to(UserId::generate(), CategoryId::generate(), "Mía");
        assert_unavailable(fakes.rename_category().execute(input).await);
    }
}
