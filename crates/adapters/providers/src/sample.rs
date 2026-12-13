//! The sample provider, behind `testing` (BAR-6 spec §4.3): it reads one JSON document, the items
//! at `v1/items?page=1` under its base URL. It shows the template's shape, and the sample job of
//! `barras-ingest` runs it.

use std::fmt;

use serde::Deserialize;
use url::Url;

use crate::client::is_allowed_origin;
use crate::{
    Attribution, BuildError, ClientSettings, ProviderClient, ProviderError, ProviderMetrics,
    UserAgent,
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
pub struct SampleProvider {
    client: ProviderClient,
    document: Url,
}

impl SampleProvider {
    /// The sample provider of the source at `base`, an `https` URL or an `http` one on a loopback
    /// host, whether or not its path ends in `/`; its requests name `user_agent`.
    pub fn new(
        base: &Url,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        let document = document_at(base).ok_or(BuildError::BaseUrl { provider: NAME })?;
        Ok(Self {
            client: ProviderClient::new(NAME, user_agent, settings, metrics)?,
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

/// Names the source's host alone: a URL's user, path and query can hold a key.
impl fmt::Debug for SampleProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SampleProvider")
            .field("host", &self.document.host_str().unwrap_or_default())
            .finish_non_exhaustive()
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

/// The URL of the document under `base`; none when `base` is not an `https` URL, nor an `http` one
/// on a loopback host.
fn document_at(base: &Url) -> Option<Url> {
    if !is_allowed_origin(base) {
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

    fn user_agent() -> UserAgent {
        UserAgent::new("barras-test", "1.2.3").unwrap()
    }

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
    fn a_base_that_is_not_https_nor_http_on_a_loopback_host_is_refused() {
        let metrics = ProviderMetrics::register(&Registry::new()).unwrap();

        for base in [
            "http://example.com/",
            "http://192.0.2.1:8080/",
            "http://[2001:db8::1]/",
            "http://localhost.example.com/",
            "http://127.0.0.1.example.com/",
            "ftp://example.com/",
            "ftp://127.0.0.1/",
            "file:///tmp/sample",
            "mailto:sample@example.com",
        ] {
            let built = SampleProvider::new(
                &Url::parse(base).unwrap(),
                &user_agent(),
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
    fn a_base_that_is_https_or_http_on_a_loopback_host_is_taken() {
        let metrics = ProviderMetrics::register(&Registry::new()).unwrap();

        for base in [
            "https://example.com/sample/",
            "http://127.0.0.1:8080/",
            "http://[::1]:8080/",
            "http://localhost:8080/",
        ] {
            let built = SampleProvider::new(
                &Url::parse(base).unwrap(),
                &user_agent(),
                ClientSettings::default(),
                &metrics,
            );

            assert!(built.is_ok(), "{base}: {built:?}");
        }
    }

    #[test]
    fn its_debug_names_the_source_s_host_alone() {
        let metrics = ProviderMetrics::register(&Registry::new()).unwrap();
        let base = Url::parse("https://user:s3cr3t@example.com/k3y-s3cr3t/?token=s3cr3t").unwrap();

        let provider =
            SampleProvider::new(&base, &user_agent(), ClientSettings::default(), &metrics).unwrap();

        assert_eq!(
            format!("{provider:?}"),
            r#"SampleProvider { host: "example.com", .. }"#
        );
    }

    #[test]
    fn the_sample_declares_its_attribution() {
        let metrics = ProviderMetrics::register(&Registry::new()).unwrap();
        let base = Url::parse("http://127.0.0.1:8080/").unwrap();

        let provider =
            SampleProvider::new(&base, &user_agent(), ClientSettings::default(), &metrics).unwrap();

        assert_eq!(provider.attribution(), ATTRIBUTION);
    }
}
