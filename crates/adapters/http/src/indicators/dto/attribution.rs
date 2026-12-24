//! `IndicatorsAttribution`: whom the figures and the rates are owed to.

use barras_indicators::domain::attribution::Attribution;
use serde::Serialize;
use utoipa::ToSchema;

/// Whom the figures or the rates are owed to.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IndicatorsAttribution {
    /// The source, named as it asks to be.
    source: &'static str,
    /// The sentence to show beside the figures.
    text: &'static str,
    /// The page the sentence links to.
    #[schema(format = "uri")]
    link: &'static str,
}

/// Each source in the shape of the wire.
pub(super) fn credited(sources: Vec<Attribution>) -> Vec<IndicatorsAttribution> {
    let sources = sources.into_iter();
    sources.map(IndicatorsAttribution::from).collect()
}

impl From<Attribution> for IndicatorsAttribution {
    fn from(attribution: Attribution) -> Self {
        let Attribution { source, text, link } = attribution;
        Self { source, text, link }
    }
}
