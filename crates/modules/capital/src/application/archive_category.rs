//! `ArchiveCategory`: a category the person no longer uses, kept for its transactions (BAR-43 spec
//! §3.4).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::category::CategoryId;
use crate::domain::errors::CapitalError;
use crate::ports::CategoryStore;

/// The category to archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveCategoryInput {
    pub user: UserId,
    pub id: CategoryId,
}

/// Archives an active category of the person's: it stays in the list, marked, no longer counts
/// against `CATEGORY_LIMIT` nor holds its name, and nothing can change it again.
pub struct ArchiveCategory {
    pub categories: Arc<dyn CategoryStore>,
    pub clock: Arc<dyn Clock>,
}

impl ArchiveCategory {
    pub async fn execute(&self, input: ArchiveCategoryInput) -> Result<(), CapitalError> {
        self.categories
            .archive(input.user, input.id, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::application::tests::{
        add, assert_code, assert_unavailable, categories_out_of_reach, category, own_of,
    };
    use crate::domain::category::Category;
    use crate::domain::transaction_kind::TransactionKind::Expense;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn the_category_stays_in_the_list_archived_at_the_clock_s_time() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let created = add(&fakes, category(user, Expense, "Mascotas")).await;
        fakes.clock.advance(Duration::minutes(3));
        let input = ArchiveCategoryInput {
            user,
            id: created.id,
        };

        fakes.archive_category().execute(input).await.unwrap();

        let archived = Category {
            archived_at: Some(OffsetDateTime::UNIX_EPOCH + Duration::minutes(3)),
            ..created
        };
        assert_eq!(own_of(&fakes, user).await, [archived]);
    }

    #[tokio::test]
    async fn a_category_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, id) in categories_out_of_reach(&fakes).await {
            let input = ArchiveCategoryInput { user, id };
            let archived = fakes.archive_category().execute(input).await;
            assert_code(archived, CapitalError::CATEGORY_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.categories.outage.set(true);
        let input = ArchiveCategoryInput {
            user: UserId::generate(),
            id: CategoryId::generate(),
        };
        assert_unavailable(fakes.archive_category().execute(input).await);
    }
}
