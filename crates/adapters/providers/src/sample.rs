//! The sample provider, behind `testing` (BAR-6 spec §4.3): it reads one JSON document, the items
//! at `v1/items?page=1` under its base URL. It shows the template's shape, and the sample job of
//! `barras-ingest` runs it.

use serde::Deserialize;
use url::Url;

use crate::{
    Attribution, BuildError, ClientSettings, ProviderClient, ProviderError, ProviderMetrics,
};

/// The sample provider's name, which labels its metrics.
pub const NAME: &str = "sample";

/// What Barras would show beside the sample's data.
pub const ATTRIBUTION: Attribution = Attribution {
    source: "Sample source",
    text: "Sample data, made up for the tests.",
    link: "https://example.com/sample",
};

/// A provider that reads the sample document from the source at its base URL.
#[derive(Debug)]
pub struct SampleProvider {
    client: ProviderClient,
    document: Url,
}

impl SampleProvider {
    /// The sample provider of the source at `base`, an `http` or `https` URL with a host, whether
    /// or not its path ends in `/`.
    pub fn new(
        base: &Url,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        let document = document_at(base).ok_or(BuildError::BaseUrl { provider: NAME })?;
        Ok(Self {
            client: ProviderClient::new(NAME, settings, metrics)?,
            document,
        })
    }

    /// What Barras shows beside the sample's data.
    pub fn attribution(&self) -> Attribution {
        ATTRIBUTION
    }

    /// Reads the sample document.
    pub async fn fetch(&self) -> Result<SampleDocument, ProviderError> {
        self.client.get_json(&self.document).await
    }
}

/// The document the sample source serves.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SampleDocument {
    /// Its items, in the source's order.
    pub items: Vec<SampleItem>,
}

/// One item of the sample document.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SampleItem {
    /// The item's id.
    pub id: String,
    /// The item's value.
    pub value: i64,
}

/// The URL of the document under `base`; none when `base` is not an `http` or `https` URL with a
/// host.
fn document_at(base: &Url) -> Option<Url> {
    if !matches!(base.scheme(), "http" | "https") || !base.has_host() {
        return None;
    }
    let mut document = base.clone();
    document
        .path_segments_mut()
        .ok()?
        .pop_if_empty()
        .extend(["v1", "items"]);
    document.set_query(Some("page=1"));
    document.set_fragment(None);
    Some(document)
}

#[cfg(test)]
mod tests {
    use prometheus::Registry;

    use super::*;

    fn document_under(base: &str) -> Option<String> {
        document_at(&Url::parse(base).unwrap()).map(String::from)
    }

    #[test]
    fn the_document_is_under_the_base_whether_or_not_its_path_ends_in_a_slash() {
        assert_eq!(
            document_under("http://127.0.0.1:8080").as_deref(),
            Some("http://127.0.0.1:8080/v1/items?page=1")
        );
        assert_eq!(
            document_under("https://example.com/sample/").as_deref(),
            Some("https://example.com/sample/v1/items?page=1")
        );
        assert_eq!(
            document_under("https://example.com/sample?page=9#top").as_deref(),
            Some("https://example.com/sample/v1/items?page=1")
        );
    }

    #[test]
    fn a_base_that_is_not_an_http_or_https_url_with_a_host_is_refused() {
        let metrics = ProviderMetrics::register(&Registry::new()).unwrap();

        for base in [
            "ftp://example.com/",
            "file:///tmp/sample",
            "mailto:sample@example.com",
        ] {
            let built = SampleProvider::new(
                &Url::parse(base).unwrap(),
                ClientSettings::default(),
                &metrics,
            );

            assert!(
                matches!(built, Err(BuildError::BaseUrl { provider: "sample" })),
                "{base}: {built:?}"
            );
        }
    }

    #[test]
    fn the_sample_declares_its_attribution() {
        let metrics = ProviderMetrics::register(&Registry::new()).unwrap();
        let base = Url::parse("http://127.0.0.1:8080/").unwrap();

        let provider = SampleProvider::new(&base, ClientSettings::default(), &metrics).unwrap();

        assert_eq!(provider.attribution(), ATTRIBUTION);
    }
}
