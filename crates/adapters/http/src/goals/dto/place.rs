//! `GoalPlace`: the account or the investment that holds a goal's money, as it travels (BAR-50 spec
//! §3.3).

use barras_goals::domain::place::{AccountId, InvestmentId, PlaceId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// One of the person's accounts or investments, by its id: one of the two, and the other `null` or
/// left out.
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GoalPlace {
    #[schema(format = "uuid")]
    account_id: Option<String>,
    #[schema(format = "uuid")]
    investment_id: Option<String>,
}

impl GoalPlace {
    /// The place, or `None` with `key`, or the field of it that is no id, refused.
    pub(super) fn read(&self, refusals: &mut Refusals, key: &str) -> Option<PlaceId> {
        match (self.account_id.as_deref(), self.investment_id.as_deref()) {
            (Some(id), None) => {
                let key = format!("{key}.accountId");
                let id = refusals.read(&key, AccountId::parse(id), IS_NOT_VALID);
                id.map(PlaceId::Account)
            }
            (None, Some(id)) => {
                let key = format!("{key}.investmentId");
                let id = refusals.read(&key, InvestmentId::parse(id), IS_NOT_VALID);
                id.map(PlaceId::Investment)
            }
            (Some(_), Some(_)) | (None, None) => {
                refusals.refuse(key, IS_NOT_VALID);
                None
            }
        }
    }
}

impl From<PlaceId> for GoalPlace {
    fn from(place: PlaceId) -> Self {
        let (account_id, investment_id) = match place {
            PlaceId::Account(id) => (Some(id.to_string()), None),
            PlaceId::Investment(id) => (None, Some(id.to_string())),
        };
        Self {
            account_id,
            investment_id,
        }
    }
}
