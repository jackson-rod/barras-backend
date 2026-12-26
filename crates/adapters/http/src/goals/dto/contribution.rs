//! `Contributions`: a page of what was set aside for a goal and taken back, as the route answers it.

use barras_goals::application::ListedContribution;
use barras_kernel::Page;
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

use super::place::GoalPlace;
use crate::timestamp::Timestamp;

/// A page of a goal's contributions, the newest first.
// No `Debug`: it holds what a person saves.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Contributions {
    #[schema(max_items = 50)]
    items: Vec<Contribution>,
    /// What `cursor` takes to read the next page; `null` on the last.
    next_cursor: Option<String>,
}

/// Money set aside for a goal, or taken back from it. It moved no money of any account.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Contribution {
    #[schema(format = "uuid")]
    id: String,
    /// `add` or `take_back`.
    kind: String,
    /// In the goal's currency.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    amount: String,
    place: GoalPlace,
    /// The same money in the place's currency; `null` when that is the goal's.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    place_amount: Option<String>,
    /// The currency of `placeAmount`, and `null` with it.
    #[schema(pattern = "^[A-Z]{3}$")]
    place_currency: Option<String>,
    /// What the two contributions of one move share; `null` for any other. Deleting one of them
    /// deletes both.
    #[schema(format = "uuid")]
    move_id: Option<String>,
    /// When the person says it happened. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    occurred_at: Timestamp,
}

impl From<Page<ListedContribution>> for Contributions {
    fn from(page: Page<ListedContribution>) -> Self {
        Self {
            items: page.items.into_iter().map(Into::into).collect(),
            next_cursor: page.next.map(|next| next.as_str().to_owned()),
        }
    }
}

impl From<ListedContribution> for Contribution {
    fn from(listed: ListedContribution) -> Self {
        let ListedContribution {
            contribution,
            place_currency,
        } = listed;
        let place_amount = contribution.place_amount;
        Self {
            id: contribution.id.to_string(),
            kind: contribution.kind.code().to_owned(),
            amount: contribution.amount.amount().to_string(),
            place: contribution.place.into(),
            place_amount: place_amount.map(|amount| amount.amount().to_string()),
            place_currency: place_currency.map(|currency| currency.as_str().to_owned()),
            move_id: contribution.move_id.map(|id| id.to_string()),
            occurred_at: contribution.occurred_at.into(),
        }
    }
}
