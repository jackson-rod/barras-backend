//! `Headlines`: a page of the headlines as the route answers it (BAR-32 spec §3.10; BAR-37 plan R8).

use barras_news::application::ListHeadlinesOutput;
use barras_news::domain::headline::{Attribution, ListedHeadline};
use serde::Serialize;
use utoipa::ToSchema;

use crate::timestamp::Timestamp;

/// A page of the headlines, the newest first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Headlines {
    #[schema(max_items = 50)]
    items: Vec<Headline>,
    /// What `cursor` takes to read the next page; `null` on the last, and always without the
    /// feature `ALL_NEWS`.
    next_cursor: Option<String>,
    /// Whether older headlines exist, whether or not the person's plan lets them be read.
    more: bool,
    /// Whom the headlines are owed to, which the screen that shows them must say; empty when there
    /// are none.
    sources: Vec<NewsAttribution>,
}

/// The headline of an article, which its link opens. Barras keeps nothing of the article's text.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Headline {
    #[schema(format = "uuid")]
    id: String,
    title: String,
    #[schema(format = "uri")]
    link: String,
    /// When the source published it. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    published_at: Timestamp,
    /// The section it was published in, as the source writes it in the link; `null` when it names
    /// none.
    #[schema(example = "economia")]
    section: Option<String>,
    /// The source, by its name in `sources`.
    #[schema(example = "El Espectador")]
    source: String,
    /// The ids of the instruments its title names; often none.
    instrument_ids: Vec<String>,
}

/// Whom the headlines are owed to.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NewsAttribution {
    /// The source, named as it asks to be.
    source: String,
    /// The sentence to show beside the headlines.
    text: String,
    /// The page the sentence links to.
    #[schema(format = "uri")]
    link: String,
}

impl Headline {
    fn of(listed: ListedHeadline, source: &str) -> Self {
        let ListedHeadline {
            id,
            headline,
            instruments,
        } = listed;
        Self {
            id: id.to_string(),
            title: headline.title().to_owned(),
            link: headline.link().to_owned(),
            published_at: headline.published_at().into(),
            section: headline.section().map(str::to_owned),
            source: source.to_owned(),
            instrument_ids: instruments.iter().map(ToString::to_string).collect(),
        }
    }
}

impl From<ListHeadlinesOutput> for Headlines {
    fn from(page: ListHeadlinesOutput) -> Self {
        let owed = page.attribution;
        let shown = !page.items.is_empty();
        Self {
            items: page
                .items
                .into_iter()
                .map(|listed| Headline::of(listed, owed.source))
                .collect(),
            next_cursor: page.next.map(|next| next.to_string()),
            more: page.more,
            sources: shown.then(|| owed.into()).into_iter().collect(),
        }
    }
}

impl From<Attribution> for NewsAttribution {
    fn from(attribution: Attribution) -> Self {
        Self {
            source: attribution.source.to_owned(),
            text: attribution.text.to_owned(),
            link: attribution.link.to_owned(),
        }
    }
}
