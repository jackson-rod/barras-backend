//! `BudgetsAttribution`: whom the figures of a person's budgets are owed to (ADR-0012).

use barras_budgets::domain::spending::Attribution;
use serde::Serialize;
use utoipa::ToSchema;

/// Whom the rates behind the progress of a person's budgets are owed to.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BudgetsAttribution {
    /// The source, named as it asks to be.
    source: String,
    /// The sentence to show beside the figures.
    text: String,
    /// The page the sentence links to.
    #[schema(format = "uri")]
    link: String,
}

impl From<Attribution> for BudgetsAttribution {
    fn from(attribution: Attribution) -> Self {
        Self {
            source: attribution.source.to_owned(),
            text: attribution.text.to_owned(),
            link: attribution.link.to_owned(),
        }
    }
}
