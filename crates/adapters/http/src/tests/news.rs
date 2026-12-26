//! The route of the headlines (BAR-32 spec §3.10, §3.17; BAR-37 plan R8), over news' use case on its
//! fake: its shape in camelCase, a query that names every parameter it breaks, what each plan
//! reads, each of its codes at its status, and what its operation documents.

use std::sync::Arc;

use barras_kernel::{
    Entitlements, FixedClock, FixedTokens, InstrumentId, Plan, Principal, Role, SessionId, UserId,
};
use barras_news::application::ListHeadlines;
use barras_news::domain::headline::TaggedHeadline;
use barras_news::ports::HeadlineStore as _;
use barras_news::testing::{FakeHeadlines, SAMPLE_ATTRIBUTION, headline};
use serde_json::{Value, json};
use time::macros::datetime;
use time::{Duration, OffsetDateTime};

use super::support::{assert_error, fixture_metrics};
use crate::testing::{TestClient, TestRequest, TestResponse};
use crate::{HttpApp, NewsUseCases, metadata_problems, news_routes};

const NOW: OffsetDateTime = datetime!(2026-12-23 15:00 UTC);

/// The tokens of a person on Lite, and of one on Pro.
const LITE: &str = "token-of-a-person-on-lite";
const PRO: &str = "token-of-a-person-on-pro";

/// An id that names no headline and no instrument.
const UNKNOWN_ID: &str = "0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b";

/// The app of news' route over the fake store, which a test steers.
struct Fixture {
    headlines: Arc<FakeHeadlines>,
    app: HttpApp,
    client: TestClient,
}

impl Fixture {
    /// The app over these headlines.
    async fn with(kept: &[TaggedHeadline]) -> Self {
        let headlines = Arc::new(FakeHeadlines::default());
        headlines.record(kept, NOW).await.unwrap();
        let clock = Arc::new(FixedClock::new(NOW));
        let use_cases = NewsUseCases {
            list_headlines: ListHeadlines {
                headlines: headlines.clone(),
                attribution: SAMPLE_ATTRIBUTION,
                clock: clock.clone(),
            },
        };
        let on_lite = Principal {
            user_id: UserId::generate(),
            session_id: SessionId::generate(),
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at: NOW + Duration::minutes(15),
            signed_in_at: None,
        };
        let on_pro = Principal {
            entitlements: Entitlements::new(Plan::Pro, None),
            ..on_lite
        };
        let tokens = FixedTokens::new().with(LITE, on_lite).with(PRO, on_pro);
        let app = HttpApp::builder(fixture_metrics())
            .routes(news_routes(use_cases))
            .authentication(Arc::new(tokens), clock)
            .build()
            .unwrap();
        let client = TestClient::new(&app);
        Self {
            headlines,
            app,
            client,
        }
    }

    async fn news(&self, token: &str, query: &str) -> TestResponse {
        let request = TestRequest::new("GET", &format!("/api/v1/news{query}"))
            .header("authorization", &format!("Bearer {token}"));
        self.client.send(request).await
    }
}

/// As many headlines, a minute apart.
fn many(count: u32) -> Vec<TaggedHeadline> {
    let one = |index| TaggedHeadline {
        headline: headline(
            "Titular",
            &format!("economia/{index}/"),
            NOW - Duration::MINUTE * index,
        ),
        instruments: vec![],
    };
    (0..count).map(one).collect()
}

#[tokio::test]
async fn a_headline_answers_its_title_its_link_and_its_tags_and_whom_it_is_owed_to() {
    let (bitcoin, ether) = (InstrumentId::generate(), InstrumentId::generate());
    let fixture = Fixture::with(&[
        TaggedHeadline {
            headline: headline("¿Sube?", "economia/cripto/sube/", NOW),
            instruments: vec![bitcoin, ether],
        },
        TaggedHeadline {
            headline: headline("Otro", "otro/", NOW - Duration::HOUR),
            instruments: vec![],
        },
    ])
    .await;
    let kept = fixture.headlines.newest(None, None, 2).await.unwrap();

    let page = fixture.news(LITE, "").await;

    assert_eq!(page.status, 200, "{}", page.json());
    assert_eq!(
        page.json()["data"],
        json!({
            "items": [
                {
                    "id": kept[0].id.to_string(),
                    "title": "¿Sube?",
                    "link": "https://www.elespectador.com/economia/cripto/sube/",
                    "publishedAt": "2026-12-23T15:00:00.000Z",
                    "section": "economia",
                    "source": "El Espectador",
                    "instrumentIds": [bitcoin.to_string(), ether.to_string()],
                },
                {
                    "id": kept[1].id.to_string(),
                    "title": "Otro",
                    "link": "https://www.elespectador.com/otro/",
                    "publishedAt": "2026-12-23T14:00:00.000Z",
                    "section": null,
                    "source": "El Espectador",
                    "instrumentIds": [],
                },
            ],
            "nextCursor": null,
            "more": false,
            "sources": [{
                "source": "El Espectador",
                "text": "Fuente: El Espectador",
                "link": "https://www.elespectador.com/",
            }],
        })
    );
    let of_none = format!("?instrumentId={UNKNOWN_ID}");
    assert_eq!(
        fixture.news(LITE, &of_none).await.json()["data"],
        json!({ "items": [], "nextCursor": null, "more": false, "sources": [] })
    );
}

#[tokio::test]
async fn pro_reads_on_with_the_cursor_and_lite_is_refused_it() {
    let fixture = Fixture::with(&many(51)).await;

    let lite = fixture.news(LITE, "").await.json();
    let first = fixture.news(PRO, "").await.json();
    let next = first["data"]["nextCursor"].as_str().unwrap();
    let last = fixture.news(PRO, &format!("?cursor={next}")).await.json();
    let refused = fixture.news(LITE, &format!("?cursor={next}")).await;

    let shape = |page: &Value| {
        let data = &page["data"];
        let held = data["items"].as_array().unwrap().len();
        (held, data["more"].clone(), data["nextCursor"].is_null())
    };
    assert_eq!(shape(&lite), (8, json!(true), true));
    assert_eq!(shape(&first), (50, json!(true), false));
    assert_eq!(shape(&last), (1, json!(false), true));
    assert_error(&refused, 403, "PLAN_REQUIRED");
}

#[tokio::test]
async fn a_query_that_breaks_a_rule_names_each_parameter() {
    let fixture = Fixture::with(&[]).await;
    let upper = UNKNOWN_ID.to_uppercase();

    let both = fixture
        .news(LITE, &format!("?instrumentId=BTC-USD&cursor={upper}"))
        .await;

    assert_error(&both, 422, "VALIDATION_FAILED");
    let invalid = json!(["is not valid"]);
    assert_eq!(
        both.json()["error"]["fields"],
        json!({ "instrumentId": invalid, "cursor": invalid })
    );
}

#[tokio::test]
async fn an_outage_is_news_unavailable_and_no_token_unauthenticated() {
    let fixture = Fixture::with(&[]).await;
    fixture.headlines.outage.set(true);

    let down = fixture.news(LITE, "").await;
    let anonymous = TestRequest::new("GET", "/api/v1/news");
    let anonymous = fixture.client.send(anonymous).await;

    assert_error(&down, 503, "NEWS_UNAVAILABLE");
    assert_error(&anonymous, 401, "UNAUTHENTICATED");
}

#[tokio::test]
async fn the_operation_lists_its_codes_its_statuses_and_its_permission() {
    let fixture = Fixture::with(&[]).await;
    let document = fixture.app.openapi();

    assert_eq!(metadata_problems(document), Vec::<String>::new());
    let document = serde_json::to_value(document).unwrap();
    let operation = &document["paths"]["/api/v1/news"]["get"];
    assert_eq!(operation["tags"], json!(["news"]));
    assert_eq!(operation["x-permission"], "news:read");
    assert_eq!(
        operation["x-error-codes"],
        json!([
            "NEWS_UNAVAILABLE",
            "PERMISSION_DENIED",
            "PLAN_REQUIRED",
            "RATE_LIMITED",
            "TOKEN_EXPIRED",
            "UNAUTHENTICATED",
            "VALIDATION_FAILED"
        ])
    );
    let statuses: Vec<_> = operation["responses"].as_object().unwrap().keys().collect();
    assert_eq!(statuses, ["200", "401", "403", "422", "429", "503"]);
}
