//! `GoalsAttribution`: whom the summary of a person's goals is owed to (ADR-0012).

use barras_goals::domain::summary::Attribution;
use serde::Serialize;
use utoipa::ToSchema;

/// Whom the rates that add up a person's goals are owed to.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GoalsAttribution {
    /// The source, named as it asks to be.
    source: String,
    /// The sentence to show beside the figures.
    text: String,
    /// The page the sentence links to.
    #[schema(format = "uri")]
    link: String,
}

impl From<Attribution> for GoalsAttribution {
    fn from(attribution: Attribution) -> Self {
        Self {
            source: attribution.source.to_owned(),
            text: attribution.text.to_owned(),
            link: attribution.link.to_owned(),
        }
    }
}
