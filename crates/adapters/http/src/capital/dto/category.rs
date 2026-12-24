//! `Category` and `Categories`: the categories of income and expenses as their routes answer them.

use barras_capital::application::ListCategoriesOutput;
use barras_capital::domain::category;
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

/// A category the signed-in person made.
// No `Debug`: it holds the name a person wrote.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Category {
    /// The id by which a transaction names the category, and by which it is renamed and archived.
    #[schema(format = "uuid")]
    id: String,
    /// `income` or `expense`. It never changes.
    kind: &'static str,
    /// The name the person gave it.
    name: String,
    /// Whether the person archived it: it is there to show what names it, and takes nothing new.
    archived: bool,
}

/// The codes of the categories everyone has. The app holds their words and their icons, and hides
/// a code it has no words for.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DefaultCategories {
    /// Those of an income, in the order to show them.
    income: Vec<&'static str>,
    /// Those of an expense, in the order to show them. `other` is a code of both kinds.
    expense: Vec<&'static str>,
}

/// Every category an income or an expense of the signed-in person may name.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Categories {
    defaults: DefaultCategories,
    /// The person's own, of both kinds, oldest first, the archived ones included.
    own: Vec<Category>,
}

impl From<category::Category> for Category {
    fn from(category: category::Category) -> Self {
        Self {
            id: category.id.to_string(),
            kind: category.kind.code(),
            name: category.name.as_str().to_owned(),
            archived: category.is_archived(),
        }
    }
}

fn codes<T: FixedCode>(items: Vec<T>) -> Vec<&'static str> {
    items.into_iter().map(T::code).collect()
}

impl From<ListCategoriesOutput> for Categories {
    fn from(listed: ListCategoriesOutput) -> Self {
        Self {
            defaults: DefaultCategories {
                income: codes(listed.income),
                expense: codes(listed.expense),
            },
            own: listed.own.into_iter().map(Category::from).collect(),
        }
    }
}
