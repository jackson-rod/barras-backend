//! The routes of indicators (BAR-32 spec §3.13, §3.17; BAR-39 plan, task 5), over their use cases on
//! the fakes: each answer in camelCase, whole and without what is missing, a query that names every
//! parameter it breaks, what each plan reads, each code at its status, and what the operations
//! document.

use std::sync::Arc;

use barras_indicators::domain::bank_rate::{AnnualRate, BankProduct, BankRate};
use barras_indicators::domain::observation::Observation;
use barras_indicators::domain::rate::{CopPerUnit, Rate, RateSource};
use barras_indicators::domain::series::Series;
use barras_indicators::testing::{Fakes, cdt, observation};
use barras_kernel::{
    Currency, Entitlements, FixedTokens, Institution, Plan, Principal, Role, SessionId, UserId,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use time::macros::{date, datetime};
use time::{Duration, OffsetDateTime};

use super::support::{assert_error, fixture_metrics};
use crate::testing::{TestClient, TestRequest, TestResponse};
use crate::{HttpApp, IndicatorsUseCases, indicators_routes, metadata_problems};

const NOW: OffsetDateTime = datetime!(2026-12-23 15:00 UTC);

/// The tokens of a person on Lite, and of one on Pro.
const LITE: &str = "token-of-a-person-on-lite";
const PRO: &str = "token-of-a-person-on-pro";

/// The app of the routes over the fakes, which a test steers.
struct Fixture {
    fakes: Fakes,
    app: HttpApp,
    client: TestClient,
}

impl Fixture {
    fn new() -> Self {
        let fakes = Fakes::default();
        fakes.clock.set(NOW);
        let use_cases = IndicatorsUseCases {
            get_indicators: fakes.get_indicators(),
            list_observations: fakes.list_observations(),
            list_bank_rates: fakes.list_bank_rates(),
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
            .routes(indicators_routes(use_cases))
            .authentication(Arc::new(tokens), fakes.clock.clone())
            .build()
            .unwrap();
        let client = TestClient::new(&app);
        Self { fakes, app, client }
    }

    async fn get(&self, token: &str, path: &str) -> TestResponse {
        let request = TestRequest::new("GET", &format!("/api/v1{path}"))
            .header("authorization", &format!("Bearer {token}"));
        self.client.send(request).await
    }

    /// The data of a 200 a person on Lite reads.
    async fn data(&self, path: &str) -> Value {
        let response = self.get(LITE, path).await;
        assert_eq!(response.status, 200, "{}", response.json());
        response.json()["data"].clone()
    }
}

fn credit(source: &str) -> Value {
    json!({ "source": source, "text": "A sample", "link": "https://example.com/" })
}

/// So many months of inflation, the newest November 2026.
fn months(count: i32) -> Vec<Observation> {
    let one = |back| {
        let month = 2026 * 12 + 10 - back;
        let period = format!("{}-{:02}", month / 12, month % 12 + 1);
        observation(&period, "6.62")
    };
    (0..count).map(one).collect()
}

#[tokio::test]
async fn the_indicators_are_each_series_two_months_the_trm_and_whom_they_are_owed_to() {
    let fixture = Fixture::new();
    fixture.fakes.observations.hold(
        Series::Inflation,
        &[
            observation("2026-11", "6.6171"),
            observation("2026-10", "-0.3"),
        ],
    );
    fixture.fakes.observations.hold(
        Series::Unemployment,
        &[observation("2026-10", "8.39"), observation("2026-08", "9")],
    );
    fixture.fakes.store.hold(&[Rate {
        currency: Currency::new("USD").unwrap(),
        valid_on: date!(2026 - 12 - 22),
        cop_per_unit: CopPerUnit::new(Decimal::new(40125, 1)).unwrap(),
        source: RateSource::DatosGovCo,
    }]);

    assert_eq!(
        fixture.data("/indicators").await,
        json!({
            "series": [
                {
                    "code": "inflation",
                    "unit": "percent",
                    "latest": { "period": "2026-11", "value": "6.62" },
                    "previous": { "period": "2026-10", "value": "-0.30" },
                },
                {
                    "code": "unemployment",
                    "unit": "percent",
                    "latest": { "period": "2026-10", "value": "8.39" },
                    "previous": null,
                },
            ],
            "trm": { "value": "4012.50", "currency": "COP", "date": "2026-12-22" },
            "sources": [credit("DANE"), credit("TRM")],
        })
    );
}

#[tokio::test]
async fn without_any_figure_each_is_null_and_nobody_is_credited() {
    let fixture = Fixture::new();

    let none = |code| json!({ "code": code, "unit": "percent", "latest": null, "previous": null });
    assert_eq!(
        fixture.data("/indicators").await,
        json!({
            "series": [none("inflation"), none("unemployment")],
            "trm": null,
            "sources": [],
        })
    );
    assert_eq!(
        fixture.data("/bank-rates").await,
        json!({ "items": [], "sources": [] })
    );
    assert_eq!(
        fixture
            .data("/indicators/observations?series=unemployment")
            .await,
        json!({
            "series": "unemployment",
            "unit": "percent",
            "items": [],
            "nextCursor": null,
            "more": false,
            "sources": [],
        })
    );
}

#[tokio::test]
async fn pro_reads_on_with_the_cursor_and_lite_is_refused_it() {
    let fixture = Fixture::new();
    fixture
        .fakes
        .observations
        .hold(Series::Inflation, &months(51));
    let path = "/indicators/observations?series=inflation";

    let lite = fixture.get(LITE, path).await.json();
    let first = fixture.get(PRO, path).await.json();
    let next = first["data"]["nextCursor"].as_str().unwrap();
    let last = fixture.get(PRO, &format!("{path}&cursor={next}")).await;
    fixture.fakes.observations.outage.set(true);
    let refused = fixture.get(LITE, &format!("{path}&cursor={next}")).await;

    let shape = |page: &Value| {
        let data = &page["data"];
        let held = data["items"].as_array().unwrap().len();
        (held, data["more"].clone(), data["nextCursor"].clone())
    };
    assert_eq!(shape(&lite), (12, json!(true), Value::Null));
    assert_eq!(shape(&first), (50, json!(true), json!("2022-10")));
    assert_eq!(
        last.json()["data"],
        json!({
            "series": "inflation",
            "unit": "percent",
            "items": [{ "period": "2022-09", "value": "6.62" }],
            "nextCursor": null,
            "more": false,
            "sources": [credit("DANE")],
        })
    );
    // Before any read: the store is down.
    assert_error(&refused, 403, "PLAN_REQUIRED");
}

#[tokio::test]
async fn a_bank_answers_its_savings_and_its_cdts_each_of_its_own_day() {
    let fixture = Fixture::new();
    let rate = |institution, product, cut_date, rate| BankRate {
        institution,
        product,
        cut_date,
        rate: AnnualRate::new(Decimal::new(rate, 2)).unwrap(),
    };
    fixture.fakes.bank_rates.hold(&[
        rate(
            Institution::Nu,
            BankProduct::Savings,
            date!(2026 - 12 - 18),
            865,
        ),
        rate(Institution::Nu, cdt(90), date!(2026 - 12 - 21), 910),
        rate(Institution::Nu, cdt(361), date!(2026 - 12 - 21), 1000),
        rate(
            Institution::Nequi,
            BankProduct::Savings,
            date!(2026 - 12 - 21),
            10,
        ),
    ]);

    let rates = fixture.data("/bank-rates").await;

    assert_eq!(
        rates,
        json!({
            "items": [
                {
                    "institution": "nu",
                    "name": "Nu",
                    "savings": { "rate": "8.65", "cutDate": "2026-12-18" },
                    "cdt": {
                        "cutDate": "2026-12-21",
                        "terms": [
                            { "minDays": 90, "maxDays": 90, "rate": "9.10" },
                            { "minDays": 361, "maxDays": null, "rate": "10.00" },
                        ],
                    },
                },
                {
                    "institution": "nequi",
                    "name": "Nequi",
                    "savings": { "rate": "0.10", "cutDate": "2026-12-21" },
                    "cdt": null,
                },
            ],
            "sources": [credit("Banks")],
        })
    );
}

#[tokio::test]
async fn a_query_that_breaks_a_rule_names_each_parameter() {
    let fixture = Fixture::new();
    let refused = async |query: &str| {
        let path = format!("/indicators/observations{query}");
        let response = fixture.get(LITE, &path).await;
        assert_error(&response, 422, "VALIDATION_FAILED");
        response.json()["error"]["fields"].clone()
    };

    let not_accepted = json!(["is not one of the accepted values"]);
    let not_valid = json!(["is not valid"]);
    assert_eq!(
        refused("?series=trm&cursor=2026-13").await,
        json!({ "series": not_accepted, "cursor": not_valid })
    );
    assert_eq!(refused("").await, json!({ "series": ["is required"] }));
    assert_eq!(
        refused("?series=inflation&cursor=2026-11-01").await,
        json!({ "cursor": not_valid })
    );
}

#[tokio::test]
async fn an_outage_is_indicators_unavailable_and_no_token_unauthenticated() {
    let fixture = Fixture::new();
    fixture.fakes.observations.outage.set(true);
    fixture.fakes.bank_rates.outage.set(true);

    for path in [
        "/indicators",
        "/indicators/observations?series=inflation",
        "/bank-rates",
    ] {
        let down = fixture.get(LITE, path).await;
        let anonymous = TestRequest::new("GET", &format!("/api/v1{path}"));
        let anonymous = fixture.client.send(anonymous).await;

        assert_error(&down, 503, "INDICATORS_UNAVAILABLE");
        assert_error(&anonymous, 401, "UNAUTHENTICATED");
    }
}

#[tokio::test]
async fn each_operation_lists_its_codes_its_statuses_and_its_permission() {
    let fixture = Fixture::new();
    let document = fixture.app.openapi();

    assert_eq!(metadata_problems(document), Vec::<String>::new());
    let document = serde_json::to_value(document).unwrap();
    let guard = [
        "PERMISSION_DENIED",
        "RATE_LIMITED",
        "TOKEN_EXPIRED",
        "UNAUTHENTICATED",
    ];
    let of_a_page = ["PLAN_REQUIRED", "VALIDATION_FAILED"];
    for (path, own, statuses) in [
        (
            "/indicators",
            &[][..],
            &["200", "401", "403", "429", "503"][..],
        ),
        (
            "/indicators/observations",
            &of_a_page[..],
            &["200", "401", "403", "422", "429", "503"][..],
        ),
        (
            "/bank-rates",
            &[][..],
            &["200", "401", "403", "429", "503"][..],
        ),
    ] {
        let operation = &document["paths"][format!("/api/v1{path}")]["get"];
        assert_eq!(operation["tags"], json!(["indicators"]), "{path}");
        assert_eq!(operation["x-permission"], "indicators:read", "{path}");
        let mut codes = vec!["INDICATORS_UNAVAILABLE"];
        codes.extend(guard.iter().chain(own));
        codes.sort_unstable();
        assert_eq!(operation["x-error-codes"], json!(codes), "{path}");
        let documented: Vec<_> = operation["responses"].as_object().unwrap().keys().collect();
        assert_eq!(documented, statuses, "{path}");
    }
}
