//! Budgets' `ExpenseCategories`, bridged to the categories capital keeps (BAR-43 spec §3.6; BAR-45
//! plan R6): a module depends on no other, so the composition root hands the call of the port to
//! capital's use case.

use async_trait::async_trait;
use barras_budgets::domain::budget::CategoryId;
use barras_budgets::domain::errors::BudgetsError;
use barras_budgets::ports::ExpenseCategories;
use barras_capital::application::ListCategories;
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_kernel::UserId;

/// The categories a person made, as capital lists them: 200 at most.
pub(crate) struct ListedCategories(pub(crate) ListCategories);

#[async_trait]
impl ExpenseCategories for ListedCategories {
    async fn takes_budget(&self, user: UserId, id: CategoryId) -> Result<bool, BudgetsError> {
        let listed = self.0.execute(user).await;
        let listed = listed.map_err(|cause| BudgetsError::Unavailable(Box::new(cause)))?;
        Ok(listed.own.iter().any(|category| {
            category.id.as_uuid() == id.as_uuid()
                && category.kind == TransactionKind::Expense
                && !category.is_archived()
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_capital::application::{ArchiveCategoryInput, CreateCategoryInput};
    use barras_capital::domain::category::Category;
    use barras_capital::domain::name::Name;
    use barras_capital::testing::Fakes;
    use barras_kernel::AppError as _;

    use super::*;

    async fn made(fakes: &Fakes, user: UserId, kind: TransactionKind, name: &str) -> Category {
        let name = Name::parse(name).unwrap();
        let input = CreateCategoryInput { user, kind, name };
        fakes.create_category().execute(input).await.unwrap()
    }

    #[tokio::test]
    async fn only_an_active_category_of_expenses_of_the_person_s_takes_a_budget() {
        let fakes = Fakes::default();
        let categories = ListedCategories(fakes.list_categories());
        let (ana, bea) = (UserId::generate(), UserId::generate());
        let pets = made(&fakes, ana, TransactionKind::Expense, "Mascotas").await;
        let rent = made(&fakes, ana, TransactionKind::Income, "Arriendo").await;
        let gone = made(&fakes, ana, TransactionKind::Expense, "Viaje").await;
        let archive = ArchiveCategoryInput {
            user: ana,
            id: gone.id,
        };
        fakes.archive_category().execute(archive).await.unwrap();

        for (user, category, expected) in [
            (ana, &pets, true),
            (bea, &pets, false),
            (ana, &rent, false),
            (ana, &gone, false),
        ] {
            let id = CategoryId::from_uuid(category.id.as_uuid());
            let takes = categories.takes_budget(user, id).await.unwrap();
            assert_eq!(takes, expected, "{:?}", category.name.as_str());
        }
        let unknown = categories.takes_budget(ana, CategoryId::generate()).await;
        assert!(!unknown.unwrap());
    }

    #[tokio::test]
    async fn capital_that_does_not_answer_is_budgets_unavailable_and_keeps_why() {
        let fakes = Fakes::default();
        fakes.categories.outage.set(true);
        let categories = ListedCategories(fakes.list_categories());

        let answer = categories.takes_budget(UserId::generate(), CategoryId::generate());

        let error = answer.await.unwrap_err();
        assert_eq!(error.code(), BudgetsError::UNAVAILABLE);
        assert!(error.source().is_some());
    }
}
