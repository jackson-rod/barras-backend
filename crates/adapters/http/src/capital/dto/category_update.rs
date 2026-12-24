//! `CategoryUpdate`: the body of `PUT /api/v1/categories/{id}`.

use barras_capital::application::RenameCategoryInput;
use barras_capital::domain::category::CategoryId;
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::name;
use crate::error::ApiError;
use crate::refusals::Refusals;

/// A category's new name. Its kind never changes.
// No `Debug`: it holds the name a person wrote.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CategoryUpdate {
    /// 1 to 64 characters, counted once the white space at both ends is trimmed.
    #[garde(skip)]
    #[schema(min_length = 1, max_length = 64)]
    name: String,
}

impl CategoryUpdate {
    pub(crate) fn into_input(
        self,
        user: UserId,
        id: CategoryId,
    ) -> Result<RenameCategoryInput, ApiError> {
        let mut refusals = Refusals::default();
        let name = name(&mut refusals, &self.name);
        let name = refusals.finish(name)?;
        Ok(RenameCategoryInput { user, id, name })
    }
}
