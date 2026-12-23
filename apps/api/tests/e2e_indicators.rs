//! The official figures and the bank rates of `barras-api` (BAR-39 plan, task 5), in-process
//! through `TestClient`, on the app `build_app` wires with indicators' ports as the binary wires
//! them: each test with a Postgres container of its own, every migration applied, and what the
//! repositories `barras-ingest` writes with kept. The test on the offline app needs no container.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_http::testing::{TestClient, TestRequest, TestResponse};
use barras_adapter_postgres::{
    BankRateRepository, DatabaseUrl, ObservationRepository, Pools, RateRepository, migrate,
};
use barras_api::{Dependencies, IndicatorsPorts, build_app};
use barras_indicators::domain::bank_rate::{AnnualRate, BankProduct, BankRate};
use barras_indicators::domain::observation::Observation;
use barras_indicators::domain::rate::{CopPerUnit, Rate, RateSource};
use barras_indicators::domain::series::Series;
use barras_indicators::ports::{BankRateStore as _, ObservationStore as _, RateStore as _};
use barras_indicators::testing::{cdt, observation};
use barras_kernel::{
    Currency, Entitlements, FixedClock, FixedTokens, Institution, Plan, Principal, Role, SessionId,
    UserId,
};
use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::macros::{date, datetime};
use time::{Date, Duration, OffsetDateTime};

const LITE: &str = "token-of-a-person-on-lite";
const PRO: &str = "token-of-a-person-on-pro";
const EXPIRED: &str = "token-that-expired";

/// The time of indicators' clock: the evening of 23 December in Bogotá, already the 24th in UTC.
const NOW: OffsetDateTime = datetime!(2026-12-24 01:00 UTC);
const TODAY: Date = date!(2026 - 12 - 23);

const INFLATION: &str = "/indicators/observations?series=inflation";

/// The app whose verifier knows the three tokens, with `dependencies` for the rest.
fn app(dependencies: Dependencies) -> TestClient {
    // Identity's clock judges the tokens, and it is the system's.
    let now = OffsetDateTime::now_utc();
    let on_lite = Principal {
        user_id: UserId::generate(),
        session_id: SessionId::generate(),
        role: Role::Trader,
        entitlements: Entitlements::lite(),
        expires_at: now + Duration::minutes(15),
        signed_in_at: Some(now),
    };
    let on_pro = Principal {
        entitlements: Entitlements::new(Plan::Pro, None),
        ..on_lite
    };
    let expired = Principal {
        expires_at: now - Duration::SECOND,
        ..on_lite
    };
    let tokens = FixedTokens::new()
        .with(LITE, on_lite)
        .with(PRO, on_pro)
        .with(EXPIRED, expired);
    let dependencies = Dependencies {
        verifier: Arc::new(tokens),
        ..dependencies
    };
    TestClient::new(build_app(dependencies).unwrap().http())
}

/// The app on a container of the test's own.
struct Fixture {
    client: TestClient,
    pools: Pools,
    _postgres: PostgresContainer,
}

impl Fixture {
    async fn start() -> Self {
        let postgres = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(postgres.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
        let client = app(Dependencies {
            indicators: IndicatorsPorts::wire(&pools, Arc::new(FixedClock::new(NOW))),
            ..Dependencies::offline().unwrap()
        });
        Self {
            client,
            pools,
            _postgres: postgres,
        }
    }

    async fn keep(&self, series: Series, months: &[Observation]) {
        let store = ObservationRepository::new(&self.pools);
        store.upsert(series, months, NOW).await.unwrap();
    }

    async fn keep_trm(&self, valid_on: Date, cop_per_unit: &str) {
        let rate = Rate {
            currency: Currency::new("USD").unwrap(),
            valid_on,
            cop_per_unit: CopPerUnit::new(cop_per_unit.parse().unwrap()).unwrap(),
            source: RateSource::DatosGovCo,
        };
        let store = RateRepository::new(&self.pools);
        store.upsert(&[rate], NOW).await.unwrap();
    }

    /// The data of a 200.
    async fn data(&self, token: &str, path: &str) -> Value {
        let response = get(&self.client, token, path).await;
        assert_eq!(response.status, 200, "{}", response.json());
        response.json()["data"].clone()
    }
}

/// So many months, the newest November 2026.
fn months(count: i32) -> Vec<Observation> {
    let one = |back| {
        let month = 2026 * 12 + 10 - back;
        let period = format!("{}-{:02}", month / 12, month % 12 + 1);
        observation(&period, "6.6171")
    };
    (0..count).map(one).collect()
}

async fn get(client: &TestClient, token: &str, path: &str) -> TestResponse {
    let request = TestRequest::new("GET", &format!("/api/v1{path}"))
        .header("authorization", &format!("Bearer {token}"));
    client.send(request).await
}

fn assert_error(response: &TestResponse, status: u16, code: &str) {
    assert_eq!(response.status, status, "{}", response.json());
    assert_eq!(response.error_code().as_deref(), Some(code));
}

/// How many months a page holds, whether there are more, and its next cursor.
fn shape(page: &Value) -> (usize, bool, Option<&str>) {
    (
        page["items"].as_array().unwrap().len(),
        page["more"].as_bool().unwrap(),
        page["nextCursor"].as_str(),
    )
}

fn dane() -> Value {
    json!({
        "source": "DANE",
        "text": "Fuente: DANE, vía OCDE",
        "link": "https://data-explorer.oecd.org/",
    })
}

#[tokio::test]
async fn a_figure_missing_is_null_and_hides_no_other() {
    let fixture = Fixture::start().await;
    let trm = json!({
        "source": "Superintendencia Financiera de Colombia",
        "text": "TRM by the Superintendencia Financiera de Colombia, on datos.gov.co, CC BY-SA 4.0.",
        "link": "https://www.datos.gov.co/d/32sa-8pi3",
    });
    let none = |code| json!({ "code": code, "unit": "percent", "latest": null, "previous": null });

    // The TRM alone: tomorrow's, published in the evening, is not today's.
    fixture.keep_trm(TODAY, "4012.35").await;
    let tomorrow = TODAY.next_day().unwrap();
    fixture.keep_trm(tomorrow, "4020").await;
    assert_eq!(
        fixture.data(LITE, "/indicators").await,
        json!({
            "series": [none("inflation"), none("unemployment")],
            "trm": { "value": "4012.35", "currency": "COP", "date": "2026-12-23" },
            "sources": [trm],
        })
    );

    // Then a series too, whose month before its newest is missing.
    let months = [
        observation("2026-11", "6.6171"),
        observation("2026-09", "6.24"),
    ];
    fixture.keep(Series::Inflation, &months).await;
    let figures = fixture.data(LITE, "/indicators").await;
    assert_eq!(
        figures["series"],
        json!([
            {
                "code": "inflation",
                "unit": "percent",
                "latest": { "period": "2026-11", "value": "6.62" },
                "previous": null,
            },
            none("unemployment"),
        ])
    );
    assert_eq!(figures["sources"], json!([dane(), trm]));
}

#[tokio::test]
async fn the_figures_come_without_a_trm() {
    let fixture = Fixture::start().await;
    fixture.keep(Series::Unemployment, &months(2)).await;

    let figures = fixture.data(LITE, "/indicators").await;

    assert_eq!(figures["trm"], Value::Null);
    let month = |period| json!({ "period": period, "value": "6.62" });
    assert_eq!(figures["series"][1]["latest"], month("2026-11"));
    assert_eq!(figures["series"][1]["previous"], month("2026-10"));
    assert_eq!(figures["sources"], json!([dane()]));
}

#[tokio::test]
async fn lite_reads_12_months_and_pro_50_a_page() {
    let fixture = Fixture::start().await;
    // The other figure's months are not this one's.
    fixture.keep(Series::Unemployment, &months(60)).await;

    fixture.keep(Series::Inflation, &months(12)).await;
    let page = fixture.data(LITE, INFLATION).await;
    assert_eq!(shape(&page), (12, false, None));
    assert_eq!(page["sources"], json!([dane()]));

    fixture.keep(Series::Inflation, &months(13)).await;
    let lite = fixture.data(LITE, INFLATION).await;
    assert_eq!(shape(&lite), (12, true, None));
    assert_eq!(
        lite["items"][0],
        json!({ "period": "2026-11", "value": "6.62" })
    );
    assert_eq!(lite["items"][11]["period"], "2025-12");
    assert_eq!(
        shape(&fixture.data(PRO, INFLATION).await),
        (13, false, None)
    );

    fixture.keep(Series::Inflation, &months(50)).await;
    assert_eq!(
        shape(&fixture.data(PRO, INFLATION).await),
        (50, false, None)
    );

    fixture.keep(Series::Inflation, &months(51)).await;
    let first = fixture.data(PRO, INFLATION).await;
    assert_eq!(shape(&first), (50, true, Some("2022-10")));
    let last = fixture
        .data(PRO, &format!("{INFLATION}&cursor=2022-10"))
        .await;
    assert_eq!(shape(&last), (1, false, None));
    assert_eq!(last["items"][0]["period"], "2022-09");
}

#[tokio::test]
async fn a_banks_rate_is_shown_for_30_days_with_the_day_of_its_cut() {
    let fixture = Fixture::start().await;
    let rate = |institution, product, days: i64, rate: &str| BankRate {
        institution,
        product,
        cut_date: TODAY - Duration::days(days),
        rate: AnnualRate::new(rate.parse().unwrap()).unwrap(),
    };
    let kept = [
        rate(Institution::Nu, BankProduct::Savings, 30, "8.65"),
        rate(Institution::Nu, cdt(90), 31, "9.10"),
        rate(Institution::Bancolombia, BankProduct::Savings, 31, "0.07"),
        rate(Institution::Bancolombia, cdt(90), 2, "9.05"),
        rate(Institution::Bancolombia, cdt(361), 2, "10"),
        rate(Institution::Bbva, cdt(90), 31, "9"),
    ];
    let store = BankRateRepository::new(&fixture.pools);
    store.upsert(&kept).await.unwrap();

    let rates = fixture.data(LITE, "/bank-rates").await;

    assert_eq!(
        rates,
        json!({
            "items": [
                {
                    "institution": "bancolombia",
                    "name": "Bancolombia",
                    "savings": null,
                    "cdt": {
                        "cutDate": "2026-12-21",
                        "terms": [
                            { "minDays": 90, "maxDays": 90, "rate": "9.05" },
                            { "minDays": 361, "maxDays": null, "rate": "10.00" },
                        ],
                    },
                },
                {
                    "institution": "nu",
                    "name": "Nu",
                    "savings": { "rate": "8.65", "cutDate": "2026-11-23" },
                    "cdt": null,
                },
            ],
            "sources": [{
                "source": "Superintendencia Financiera de Colombia",
                "text": "Bank rates by the Superintendencia Financiera de Colombia, on datos.gov.co, CC BY-SA 4.0.",
                "link": "https://www.datos.gov.co/d/axk9-g2nh",
            }],
        })
    );
}

// Every request but the last of each path is answered before the stores, so none needs a container.
// No role lacks `indicators:read`, so none is answered `PERMISSION_DENIED`: the bearer guard's own
// tests hold it.
#[tokio::test]
async fn each_refusal_answers_its_code_and_the_offline_app_indicators_unavailable() {
    let client = app(Dependencies::offline().unwrap());

    for path in ["/indicators", INFLATION, "/bank-rates"] {
        let anonymous = TestRequest::new("GET", &format!("/api/v1{path}"));
        assert_error(&client.send(anonymous).await, 401, "UNAUTHENTICATED");
        assert_error(&get(&client, EXPIRED, path).await, 401, "TOKEN_EXPIRED");
        let down = get(&client, LITE, path).await;
        assert_error(&down, 503, "INDICATORS_UNAVAILABLE");
    }

    let cursor = format!("{INFLATION}&cursor=2025-11");
    assert_error(&get(&client, LITE, &cursor).await, 403, "PLAN_REQUIRED");
    let malformed = "/indicators/observations?series=trm&cursor=november";
    let malformed = get(&client, PRO, malformed).await;
    assert_error(&malformed, 422, "VALIDATION_FAILED");
    assert_eq!(
        malformed.json()["error"]["fields"],
        json!({
            "series": ["is not one of the accepted values"],
            "cursor": ["is not valid"],
        })
    );
}
