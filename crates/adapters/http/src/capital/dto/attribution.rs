//! `CapitalAttribution`: whom the figures of a person's capital are owed to, as Home and the list of
//! investments answer it (ADR-0012).

use barras_capital::domain::exchange_rate::Attribution;
use serde::Serialize;
use utoipa::ToSchema;

/// Whom the rates, or the market prices, behind the figures of a person's capital are owed to.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CapitalAttribution {
    /// The source, named as it asks to be.
    source: String,
    /// The sentence to show beside the figures.
    text: String,
    /// The page the sentence links to.
    #[schema(format = "uri")]
    link: String,
}

impl From<Attribution> for CapitalAttribution {
    fn from(attribution: Attribution) -> Self {
        Self {
            source: attribution.source.to_owned(),
            text: attribution.text.to_owned(),
            link: attribution.link.to_owned(),
        }
    }
}
