//! `ListCategories`: every category the signed-in person's transactions may name (BAR-43 spec
//! §3.4).

use std::sync::Arc;

use barras_kernel::fixed_code::offered;
use barras_kernel::{ExpenseCategory, UserId};

use crate::domain::category::Category;
use crate::domain::errors::CapitalError;
use crate::domain::income_category::IncomeCategory;
use crate::ports::CategoryStore;

/// The categories everyone has, by kind, and the person's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListCategoriesOutput {
    pub income: Vec<IncomeCategory>,
    pub expense: Vec<ExpenseCategory>,
    /// Oldest first, the archived ones included, so that each one a transaction names can be shown.
    pub own: Vec<Category>,
}

/// Reads the person's own categories, in one query, beside the ones of the catalogs.
pub struct ListCategories {
    pub categories: Arc<dyn CategoryStore>,
}

impl ListCategories {
    pub async fn execute(&self, user: UserId) -> Result<ListCategoriesOutput, CapitalError> {
        Ok(ListCategoriesOutput {
            income: offered(),
            expense: offered(),
            own: self.categories.list(user).await?,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::FixedCode;
    use time::Duration;

    use super::*;

    use crate::application::tests::{add, assert_unavailable, category, own_of, retire};
    use crate::domain::category::CategoryId;
    use crate::domain::transaction_kind::TransactionKind::{Expense, Income};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_person_who_made_none_has_the_ones_of_the_catalogs() {
        let fakes = Fakes::default();
        let listed = fakes.list_categories().execute(UserId::generate()).await;
        let listed = listed.unwrap();
        assert_eq!(listed.income, IncomeCategory::ALL);
        assert_eq!(listed.expense, ExpenseCategory::ALL);
        assert_eq!(listed.own, []);
    }

    #[tokio::test]
    async fn it_holds_the_person_s_own_alone_oldest_first_the_archived_marked() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.clock.advance(Duration::hours(2));
        let newest = add(&fakes, category(user, Income, "Arriendos")).await;
        fakes.clock.advance(Duration::hours(-2));
        let oldest = add(&fakes, category(user, Expense, "Mascotas")).await;
        add(&fakes, category(UserId::generate(), Expense, "Mascotas")).await;
        retire(&fakes, user, oldest.id).await;

        let own = own_of(&fakes, user).await;

        let marked: Vec<_> = own.iter().map(|own| (own.id, own.is_archived())).collect();
        assert_eq!(marked, [(oldest.id, true), (newest.id, false)]);
    }

    #[tokio::test]
    async fn categories_created_at_the_same_time_come_in_the_order_of_their_ids() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let mut ids: Vec<CategoryId> = Vec::new();
        for name in ["A", "B", "C"] {
            ids.push(add(&fakes, category(user, Expense, name)).await.id);
        }
        ids.sort();

        let own = own_of(&fakes, user).await;

        assert_eq!(own.iter().map(|own| own.id).collect::<Vec<_>>(), ids);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.categories.outage.set(true);
        assert_unavailable(fakes.list_categories().execute(UserId::generate()).await);
    }
}
