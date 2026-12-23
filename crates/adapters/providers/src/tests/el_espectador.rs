//! The contract tests of El Espectador's feed (BAR-37 plan, task 4): the provider against recorded
//! sources, each answering from a recording in `tests/fixtures/el_espectador/`. The real feed holds
//! whole articles, so its structure alone is recorded, with invented texts. A recorded source needs
//! no Docker, so these run in `just test`.

use std::error::Error as _;

use barras_kernel::AppError as _;
use barras_news::domain::headline::FeedItem;
use barras_news::ports::HeadlineSource as _;
use barras_testkit::RecordedSource;
use prometheus::Registry;

use super::attempts;
use crate::client::tests::answering_once;
use crate::{
    ClientSettings, EL_ESPECTADOR_ATTRIBUTION, ElEspectadorProvider, ProviderError,
    ProviderMetrics, SourceUrl, UserAgent,
};

async fn recorded(name: &str) -> RecordedSource {
    RecordedSource::start(format!(
        "{}/tests/fixtures/el_espectador/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await
}

fn provider_at(url: &str, registry: &Registry) -> ElEspectadorProvider {
    let metrics = ProviderMetrics::register(registry).unwrap();
    ElEspectadorProvider::new(
        &SourceUrl::parse(url).unwrap(),
        &UserAgent::new("barras-ingest", "1.2.3").unwrap(),
        ClientSettings::default(),
        &metrics,
    )
    .unwrap()
}

/// The provider of the feed that `source` serves, at the path of the real one.
fn provider_of(source: &RecordedSource, registry: &Registry) -> ElEspectadorProvider {
    let path = "/arc/outboundfeeds/discover/category/economia/";
    provider_at(&format!("{}{path}", source.url()), registry)
}

fn item(title: &str, path: &str, published_at: &str) -> FeedItem {
    FeedItem {
        title: title.to_owned(),
        link: format!("https://www.elespectador.com/{path}"),
        published_at: published_at.to_owned(),
    }
}

#[tokio::test]
async fn reads_the_title_the_link_and_the_date_of_each_item_and_nothing_of_its_article() {
    let source = recorded("success").await;
    let registry = Registry::new();

    let items = provider_of(&source, &registry).fetch().await.unwrap();

    // Whole, so no word of a description, an author, an article or a photograph is among them.
    let expected = [
        item(
            "¿Sube el café inventado? Tres claves & un ejemplo",
            "economia/titular-inventado-uno/",
            "Wed, 23 Dec 2026 14:05:00 +0000",
        ),
        item(
            "Bitcóin de mentira cierra una semana de prueba",
            "economia/criptomonedas/titular-inventado-dos/",
            "Wed, 23 Dec 2026 11:30:12 +0000",
        ),
        item(
            "Un país imaginario estrena moneda",
            "mundo/titular-inventado-tres/",
            "Tue, 22 Dec 2026 23:59:59 +0000",
        ),
    ];
    assert_eq!(items, expected);
    assert_eq!(attempts(&registry, "el_espectador"), ["succeeded 1"]);
}

#[tokio::test]
async fn tries_a_5xx_again_and_reads_the_feed_that_follows() {
    let source = recorded("unavailable_then_success").await;
    let registry = Registry::new();

    let items = provider_of(&source, &registry).items().await.unwrap();

    assert_eq!(items.len(), 3);
    assert_eq!(
        attempts(&registry, "el_espectador"),
        ["succeeded 1", "unavailable 1"]
    );
}

#[tokio::test]
async fn refuses_a_feed_cut_short_and_a_page_that_is_none_and_asks_for_neither_again() {
    let source = recorded("not_the_document").await;
    let registry = Registry::new();
    let provider = provider_of(&source, &registry);

    for _ in 0..2 {
        let error = provider.items().await.unwrap_err();
        assert_eq!(error.code(), "NEWS_FEED_FAILED");
        let cause = error.source().unwrap().downcast_ref::<ProviderError>();
        assert_eq!(cause.unwrap().code(), "PROVIDER_UNEXPECTED_RESPONSE");
    }
    assert_eq!(
        attempts(&registry, "el_espectador"),
        ["unexpected_response 2"]
    );
}

#[tokio::test]
async fn a_feed_over_2_mib_is_refused_unread_and_not_asked_for_again() {
    let (url, server) = answering_once(b"HTTP/1.1 200 OK\r\ncontent-length: 2097153\r\n\r\n").await;
    let registry = Registry::new();

    let error = provider_at(url.as_str(), &registry).fetch().await;

    let error = error.unwrap_err();
    assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
    assert_eq!(
        error.source().unwrap().to_string(),
        "the body is longer than 2097152 bytes"
    );
    assert_eq!(
        attempts(&registry, "el_espectador"),
        ["unexpected_response 1"]
    );
    server.await.unwrap();
}

#[test]
fn its_debug_names_the_sources_host_alone() {
    let url = "https://user:secret@www.elespectador.com/feed/?key=secret";
    let shown = format!("{:?}", provider_at(url, &Registry::new()));
    assert_eq!(
        shown,
        r#"ElEspectadorProvider { host: "www.elespectador.com", .. }"#
    );
}

#[test]
fn its_attribution_names_el_espectador_and_links_to_it() {
    let provider = provider_at("https://www.elespectador.com/feed/", &Registry::new());
    let attribution = provider.attribution();
    assert_eq!(attribution, EL_ESPECTADOR_ATTRIBUTION);
    assert_eq!(attribution.source, "El Espectador");
    assert_eq!(attribution.text, "Fuente: El Espectador");
    assert_eq!(attribution.link, "https://www.elespectador.com/");
}
