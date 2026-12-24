//! `NewCategory`: the body of `POST /api/v1/categories`.

use barras_capital::application::CreateCategoryInput;
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::name;
use crate::error::ApiError;
use crate::refusals::Refusals;

/// A new category of the person's own.
// No `Debug`: it holds the name a person wrote.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewCategory {
    /// `income` or `expense`. It never changes afterwards.
    #[garde(skip)]
    kind: String,
    /// 1 to 64 characters, counted once the white space at both ends is trimmed.
    #[garde(skip)]
    #[schema(min_length = 1, max_length = 64)]
    name: String,
}

impl NewCategory {
    pub(crate) fn into_input(self, user: UserId) -> Result<CreateCategoryInput, ApiError> {
        let mut refusals = Refusals::default();
        let kind = refusals.code::<TransactionKind>("kind", &self.kind);
        let name = name(&mut refusals, &self.name);
        let (kind, name) = refusals.finish(kind.zip(name))?;
        Ok(CreateCategoryInput { user, kind, name })
    }
}
