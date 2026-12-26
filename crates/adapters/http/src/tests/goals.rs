//! The routes of goals (BAR-50 spec §3.9), over the module's use cases on its fakes: each answers
//! its shape in camelCase, a body or a query that breaks a rule names every field it breaks at once,
//! a repeat answers 200, an id out of its age is refused on the field that holds it, and each of the
//! module's codes answers its status.

use std::sync::Arc;

use barras_goals::domain::place::{AccountId, InvestmentId, Place, PlaceId};
use barras_goals::testing::Fakes;
use barras_kernel::{
    Clock, Currency, Entitlements, Figure, FixedTokens, Principal, Role, SessionId, UserId, uuid_at,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use time::Duration;
use utoipa::openapi::path::HttpMethod;

use super::support::{assert_error, fixture_metrics};
use crate::testing::{TestClient, TestRequest, TestResponse};
use crate::{GoalsUseCases, HttpApp, goals_routes, metadata_problems};

const TOKEN: &str = "token-of-the-fixture";
const OTHER_TOKEN: &str = "token-of-another-person";

/// An id that names nothing.
const UNKNOWN_ID: &str = "0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b";

/// The fakes' time, as an answer writes it.
const NOW: &str = "2026-12-25T17:00:00.000Z";

/// The app of the routes over the fakes, which a test steers, as `user`, its person.
struct Fixture {
    user: UserId,
    fakes: Fakes,
    app: HttpApp,
    client: TestClient,
}

impl Fixture {
    fn new() -> Self {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let principal = |user_id| Principal {
            user_id,
            session_id: SessionId::generate(),
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at: fakes.clock.now() + Duration::minutes(15),
            signed_in_at: None,
        };
        let tokens = FixedTokens::new()
            .with(TOKEN, principal(user))
            .with(OTHER_TOKEN, principal(UserId::generate()));
        let clock: Arc<dyn Clock> = fakes.clock.clone();
        let app = HttpApp::builder(fixture_metrics())
            .routes(goals_routes(use_cases(&fakes)))
            .authentication(Arc::new(tokens), clock)
            .build()
            .unwrap();
        let client = TestClient::new(&app);
        Self {
            user,
            fakes,
            app,
            client,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> TestResponse {
        let mut request = TestRequest::new(method, &format!("/api/v1/goals{path}"))
            .header("authorization", &format!("Bearer {token}"));
        if let Some(body) = body {
            request = request.json(&body);
        }
        self.client.send(request).await
    }

    async fn post(&self, path: &str, body: Value) -> TestResponse {
        self.send("POST", path, TOKEN, Some(body)).await
    }

    async fn get(&self, path: &str) -> TestResponse {
        self.send("GET", path, TOKEN, None).await
    }

    /// An id made so many days ago.
    fn id(&self, days: i64) -> String {
        uuid_at(self.fakes.clock.now() - Duration::days(days)).to_string()
    }

    /// A goal of 100 dollars, which must be created; answers its id.
    async fn goal(&self) -> String {
        let created = self.post("", trip(&self.id(0))).await;
        assert_eq!(created.status, 201, "{}", created.json());
        created.json()["data"]["id"].as_str().unwrap().to_owned()
    }

    /// Puts a place of the person's, which holds 1,000 of `currency`, and answers it as a body names
    /// it.
    fn place(&self, id: PlaceId, currency: Currency) -> Value {
        let place = Place {
            id,
            currency,
            takes_goals: true,
            holds: Figure::of_sum(Decimal::from(1_000)).unwrap(),
            is_archived: false,
        };
        self.fakes.places.add(self.user, place);
        match id {
            PlaceId::Account(id) => json!({ "accountId": id.to_string() }),
            PlaceId::Investment(id) => json!({ "investmentId": id.to_string() }),
        }
    }

    fn account(&self, currency: Currency) -> Value {
        self.place(PlaceId::Account(AccountId::generate()), currency)
    }

    /// The fields that `body` is refused for at `path`.
    async fn refused(&self, path: &str, body: Value) -> Value {
        let response = self.post(path, body).await;
        assert_error(&response, 422, "VALIDATION_FAILED");
        response.json()["error"]["fields"].take()
    }
}

fn use_cases(fakes: &Fakes) -> GoalsUseCases {
    GoalsUseCases {
        list: fakes.list_goals(),
        create: fakes.create_goal(),
        get: fakes.get_goal(),
        edit: fakes.edit_goal(),
        achieve: fakes.achieve_goal(),
        close: fakes.close_goal(),
        contributions: fakes.list_contributions(),
        record: fakes.record_contribution(),
        move_money: fakes.move_money(),
        delete: fakes.delete_contribution(),
    }
}

fn trip(id: &str) -> Value {
    json!({
        "id": id,
        "name": " Viaje ",
        "target": "100",
        "currency": "USD",
        "dueOn": "2027-02-10"
    })
}

fn contribution(id: &str, kind: &str, amount: &str, place: &Value) -> Value {
    json!({
        "id": id,
        "kind": kind,
        "amount": amount,
        "place": place,
        "occurredAt": "2026-12-20T08:00:00-05:00"
    })
}

fn moved(ids: [&str; 2], from: &Value, to: &Value) -> Value {
    json!({
        "takeBackId": ids[0],
        "addId": ids[1],
        "from": from,
        "to": to,
        "amount": "10",
        "occurredAt": "2026-12-21T12:00:00Z"
    })
}

/// A place as an answer writes it, both its fields there.
fn shown(place: &Value) -> Value {
    json!({ "accountId": place["accountId"], "investmentId": place["investmentId"] })
}

#[tokio::test]
async fn a_goal_is_created_once_read_edited_and_listed_with_the_summary() {
    let fixture = Fixture::new();
    let id = fixture.id(0);
    let created = fixture.post("", trip(&id)).await;
    assert_eq!(created.status, 201, "{}", created.json());
    let mut goal = json!({
        "id": id,
        "name": "Viaje",
        "target": "100.00",
        "currency": "USD",
        "dueOn": "2027-02-10",
        "state": "active",
        "saved": "0.00",
        "percent": "0.00",
        "remaining": "100.00",
        "monthly": "33.33",
        "heldIn": [],
        "achievedAt": null,
        "achievedByHand": false,
        "tookDays": null,
        "closedAt": null,
        "createdAt": NOW
    });
    assert_eq!(created.json()["data"], goal);
    let repeated = fixture.post("", trip(&id)).await;
    assert_eq!((repeated.status, &repeated.json()["data"]), (200, &goal));
    let path = format!("/{id}");
    assert_eq!(fixture.get(&path).await.json()["data"], goal);

    let change = json!({ "name": "Viaje largo", "target": "200.5", "dueOn": null });
    let edited = fixture.send("PUT", &path, TOKEN, Some(change)).await;
    assert_eq!(edited.status, 200, "{}", edited.json());
    goal["name"] = json!("Viaje largo");
    goal["target"] = json!("200.50");
    goal["remaining"] = json!("200.50");
    (goal["dueOn"], goal["monthly"]) = (Value::Null, Value::Null);
    assert_eq!(edited.json()["data"], goal);

    let summary = json!({
        "count": 1,
        "currency": "COP",
        "sums": { "saved": "0.00", "targets": "802000.00", "percent": "0.00" },
        "unconverted": []
    });
    let sources = json!([{
        "source": "The bank",
        "text": "Rates of the bank",
        "link": "https://bank.example"
    }]);
    let expected =
        json!({ "summary": summary, "items": [goal], "nextCursor": null, "sources": sources });
    for query in ["", "?state=active"] {
        assert_eq!(fixture.get(query).await.json()["data"], expected);
    }
    let achieved = fixture.get("?state=achieved").await.json();
    assert_eq!(achieved["data"]["items"], json!([]));
    assert_eq!(achieved["data"]["summary"], summary);
}

#[tokio::test]
async fn a_currency_without_a_rate_leaves_the_sums_or_blanks_them() {
    let fixture = Fixture::new();
    let mut bolivars = trip(&fixture.id(0));
    bolivars["currency"] = json!("VES");
    assert_eq!(fixture.post("", bolivars).await.status, 201);
    let summary = async || fixture.get("").await.json()["data"]["summary"].take();
    let unconverted = json!([{ "currency": "VES", "saved": "0.00", "targets": "100.00" }]);
    let nothing = json!({ "saved": "0.00", "targets": "0.00", "percent": null });
    let left_out = json!({
        "count": 1, "currency": "COP", "sums": nothing, "unconverted": unconverted
    });
    assert_eq!(summary().await, left_out);

    fixture.fakes.person.change(fixture.user, |settings| {
        settings.display_currency = Currency::VES;
    });
    let blank = json!({
        "count": 1, "currency": "VES", "sums": null, "unconverted": unconverted
    });
    assert_eq!(summary().await, blank);
}

#[tokio::test]
async fn money_is_set_aside_moved_listed_and_undone() {
    let fixture = Fixture::new();
    let goal = fixture.goal().await;
    let dollars = fixture.account(Currency::USD);
    let pesos = fixture.place(PlaceId::Investment(InvestmentId::generate()), Currency::COP);
    let path = format!("/{goal}/contributions");
    let first = contribution(&fixture.id(0), "add", "40", &dollars);
    let recorded = fixture.post(&path, first.clone()).await;
    assert_eq!(recorded.status, 201, "{}", recorded.json());
    let held = json!([{
        "place": shown(&dollars), "amount": "40.00", "placeAmount": "40.00",
        "placeCurrency": "USD", "isCovered": true
    }]);
    let answer = recorded.json()["data"].take();
    assert_eq!(
        (&answer["saved"], &answer["heldIn"]),
        (&json!("40.00"), &held)
    );
    let repeated = fixture.post(&path, first.clone()).await;
    assert_eq!((repeated.status, &repeated.json()["data"]), (200, &answer));

    let ids = [fixture.id(0), fixture.id(0)];
    let mut body = moved([&ids[0], &ids[1]], &dollars, &pesos);
    body["toAmount"] = json!("40000");
    let moves = format!("/{goal}/moves");
    let after = fixture.post(&moves, body.clone()).await;
    assert_eq!(after.status, 201, "{}", after.json());
    let after = after.json()["data"].take();
    assert_eq!(after["saved"], json!("40.00"));
    let reached = json!({
        "place": shown(&pesos), "amount": "10.00", "placeAmount": "40000.00",
        "placeCurrency": "COP", "isCovered": false
    });
    assert_eq!(after["heldIn"][1], reached);
    assert_eq!(fixture.post(&moves, body).await.status, 200);

    let listed = fixture.get(&path).await.json()["data"].take();
    let half = |id: &str, kind: &str, place: &Value| {
        json!({
            "id": id, "kind": kind, "amount": "10.00", "place": shown(place),
            "placeAmount": null, "placeCurrency": null, "moveId": ids[0],
            "occurredAt": "2026-12-21T12:00:00.000Z"
        })
    };
    let mut halves = vec![
        half(&ids[0], "take_back", &dollars),
        half(&ids[1], "add", &pesos),
    ];
    halves[1]["placeAmount"] = json!("40000.00");
    halves[1]["placeCurrency"] = json!("COP");
    halves.sort_by_key(|half| std::cmp::Reverse(half["id"].to_string()));
    let oldest = json!({
        "id": first["id"], "kind": "add", "amount": "40.00", "place": shown(&dollars),
        "placeAmount": null, "placeCurrency": null, "moveId": null,
        "occurredAt": "2026-12-20T13:00:00.000Z"
    });
    halves.push(oldest);
    assert_eq!(listed, json!({ "items": halves, "nextCursor": null }));

    let undone = format!("{path}/{}", ids[1]);
    let undone = fixture.send("DELETE", &undone, TOKEN, None).await;
    assert_eq!((undone.status, &undone.json()["data"]), (200, &answer));
}

#[tokio::test]
async fn a_goal_is_achieved_by_hand_and_closed_as_often_as_it_is_sent() {
    let fixture = Fixture::new();
    let goal = fixture.goal().await;
    for _ in 0..2 {
        let achieved = fixture
            .send("POST", &format!("/{goal}/achieve"), TOKEN, None)
            .await;
        assert_eq!(achieved.status, 200);
        let data = achieved.json()["data"].take();
        let shown = ["state", "achievedAt", "achievedByHand", "tookDays"].map(|key| &data[key]);
        let expected = [json!("achieved"), json!(NOW), json!(true), json!(0)];
        assert_eq!(shown, expected.each_ref());
    }
    for _ in 0..2 {
        let closed = fixture
            .send("POST", &format!("/{goal}/close"), TOKEN, None)
            .await;
        assert_eq!((closed.status, &closed.json()["data"]), (200, &Value::Null));
    }
    let data = fixture.get(&format!("/{goal}")).await.json()["data"].take();
    assert_eq!(data["state"], "closed");
    assert_eq!(
        (&data["closedAt"], &data["achievedAt"]),
        (&json!(NOW), &json!(NOW))
    );
    let again = fixture
        .send("POST", &format!("/{goal}/achieve"), TOKEN, None)
        .await;
    assert_error(&again, 409, "GOAL_CLOSED");
}

#[tokio::test]
async fn a_body_names_every_field_that_breaks_its_rule() {
    let fixture = Fixture::new();
    let goal = fixture.goal().await;
    let contributions = format!("/{goal}/contributions");
    let moves = format!("/{goal}/moves");
    let (required, accepted, valid) = (
        json!(["is required"]),
        json!(["is not one of the accepted values"]),
        json!(["is not valid"]),
    );
    assert_eq!(
        fixture.refused("", json!({})).await,
        json!({ "id": required, "name": required, "target": required, "currency": required })
    );
    let wrong = json!({
        "id": "x", "name": " ", "target": "0", "currency": "XXX", "dueOn": "10/02/2027"
    });
    assert_eq!(
        fixture.refused("", wrong).await,
        json!({
            "id": valid, "name": valid, "target": valid, "currency": accepted, "dueOn": valid
        })
    );
    assert_eq!(
        fixture.refused(&contributions, json!({})).await,
        json!({
            "id": required, "kind": required, "amount": required, "place": required,
            "occurredAt": required
        })
    );
    let wrong = json!({
        "id": "x", "kind": "move", "amount": "1.001", "place": { "accountId": "x" },
        "placeAmount": "-1", "occurredAt": "ayer"
    });
    assert_eq!(
        fixture.refused(&contributions, wrong).await,
        json!({
            "id": valid, "kind": accepted, "amount": valid, "place.accountId": valid,
            "placeAmount": valid, "occurredAt": valid
        })
    );
    assert_eq!(
        fixture.refused(&moves, json!({})).await,
        json!({
            "takeBackId": required, "addId": required, "from": required, "to": required,
            "amount": required, "occurredAt": required
        })
    );
    let wrong = json!({
        "takeBackId": "x", "addId": "x", "amount": "0", "fromAmount": "0", "toAmount": "0",
        "from": { "investmentId": "x" }, "to": { "accountId": UNKNOWN_ID, "investmentId": UNKNOWN_ID },
        "occurredAt": "ayer"
    });
    assert_eq!(
        fixture.refused(&moves, wrong).await,
        json!({
            "takeBackId": valid, "addId": valid, "amount": valid, "fromAmount": valid,
            "toAmount": valid, "from.investmentId": valid, "to": valid, "occurredAt": valid
        })
    );
    // One id and one place twice.
    let (id, place) = (fixture.id(0), fixture.account(Currency::USD));
    assert_eq!(
        fixture
            .refused(&moves, moved([&id, &id], &place, &place))
            .await,
        json!({ "addId": valid, "to": valid })
    );

    let update = Some(json!({ "target": "-1", "dueOn": "2027-2-1" }));
    let update = fixture
        .send("PUT", &format!("/{goal}"), TOKEN, update)
        .await;
    assert_error(&update, 422, "VALIDATION_FAILED");
    let fields = json!({ "name": required, "target": valid, "dueOn": valid });
    assert_eq!(update.json()["error"]["fields"], fields);

    let queried = fixture.get("?state=open&cursor=x").await;
    assert_error(&queried, 422, "VALIDATION_FAILED");
    let fields = json!({ "state": accepted, "cursor": valid });
    assert_eq!(queried.json()["error"]["fields"], fields);
    let queried = fixture.get(&format!("{contributions}?cursor=x")).await;
    assert_error(&queried, 422, "VALIDATION_FAILED");
}

#[tokio::test]
async fn an_id_out_of_its_age_is_refused_on_the_field_that_holds_it() {
    let fixture = Fixture::new();
    let valid = json!(["is not valid"]);
    let (old, new) = (fixture.id(91), fixture.id(0));
    assert_eq!(
        fixture.refused("", trip(&old)).await,
        json!({ "id": valid })
    );

    let goal = fixture.goal().await;
    let [from, to] = [(); 2].map(|()| fixture.account(Currency::USD));
    let path = format!("/{goal}/contributions");
    let body = contribution(&old, "add", "50", &from);
    assert_eq!(fixture.refused(&path, body).await, json!({ "id": valid }));
    let recorded = fixture
        .post(&path, contribution(&new, "add", "50", &from))
        .await;
    assert_eq!(recorded.status, 201);

    let path = format!("/{goal}/moves");
    let (another, older) = (fixture.id(0), fixture.id(92));
    for (ids, fields) in [
        ([&*old, &*another], json!({ "takeBackId": valid })),
        ([&*another, &*old], json!({ "addId": valid })),
        (
            [&*old, &*older],
            json!({ "takeBackId": valid, "addId": valid }),
        ),
    ] {
        assert_eq!(fixture.refused(&path, moved(ids, &from, &to)).await, fields);
    }
}

#[tokio::test]
async fn each_refusal_answers_its_own_code() {
    let fixture = Fixture::new();
    let goal = fixture.goal().await;
    let place = fixture.account(Currency::USD);
    let path = format!("/{goal}/contributions");
    let mut past = trip(&fixture.id(0));
    past["dueOn"] = json!("2026-12-25");
    assert_error(&fixture.post("", past).await, 422, "GOAL_DATE_NOT_VALID");
    let mut other = trip(&goal);
    other["target"] = json!("5");
    assert_error(&fixture.post("", other).await, 409, "RECORD_ID_TAKEN");

    let mut converted = contribution(&fixture.id(0), "add", "1", &place);
    converted["placeAmount"] = json!("1");
    let mut future = contribution(&fixture.id(0), "add", "1", &place);
    future["occurredAt"] = json!("2026-12-26T00:00:00Z");
    let unknown = json!({ "accountId": UNKNOWN_ID });
    let mine = |kind, amount, place| contribution(&fixture.id(0), kind, amount, place);
    for (body, status, code) in [
        (converted, 422, "CONVERTED_AMOUNT_NOT_VALID"),
        (future, 422, "CONTRIBUTION_DATE_NOT_VALID"),
        (mine("add", "1", &unknown), 404, "GOAL_PLACE_NOT_FOUND"),
        (mine("take_back", "1", &place), 409, "GOAL_MONEY_NOT_THERE"),
    ] {
        assert_error(&fixture.post(&path, body).await, status, code);
    }
    let id = fixture.id(0);
    let recorded = fixture
        .post(&path, contribution(&id, "add", "100", &place))
        .await;
    assert_eq!(recorded.json()["data"]["state"], "achieved");
    assert_error(
        &fixture.post(&path, mine("add", "1", &place)).await,
        409,
        "GOAL_ACHIEVED",
    );
    let one = format!("{path}/{id}");
    assert_eq!(fixture.send("DELETE", &one, TOKEN, None).await.status, 200);
    let again = fixture.send("DELETE", &one, TOKEN, None).await;
    assert_error(&again, 404, "CONTRIBUTION_NOT_FOUND");
    let sent_again = fixture
        .post(&path, contribution(&id, "add", "100", &place))
        .await;
    assert_error(&sent_again, 409, "RECORD_DELETED");
}

/// Every route on one goal, with a body it reads.
fn routes_of(fixture: &Fixture, goal: &str) -> Vec<(&'static str, String, Option<Value>)> {
    let [from, to] = [(); 2].map(|()| fixture.account(Currency::USD));
    let change = json!({ "name": "Otra", "target": "1" });
    let (first, second) = (fixture.id(0), fixture.id(0));
    vec![
        ("GET", format!("/{goal}"), None),
        ("PUT", format!("/{goal}"), Some(change)),
        ("POST", format!("/{goal}/achieve"), None),
        ("POST", format!("/{goal}/close"), None),
        ("GET", format!("/{goal}/contributions"), None),
        (
            "POST",
            format!("/{goal}/contributions"),
            Some(contribution(&fixture.id(0), "add", "1", &from)),
        ),
        (
            "POST",
            format!("/{goal}/moves"),
            Some(moved([&first, &second], &from, &to)),
        ),
        (
            "DELETE",
            format!("/{goal}/contributions/{UNKNOWN_ID}"),
            None,
        ),
    ]
}

#[tokio::test]
async fn another_person_s_goal_answers_as_one_that_does_not_exist() {
    let fixture = Fixture::new();
    let goal = fixture.goal().await;
    for (method, path, body) in routes_of(&fixture, UNKNOWN_ID) {
        let response = fixture.send(method, &path, TOKEN, body).await;
        assert_error(&response, 404, "GOAL_NOT_FOUND");
    }
    // Their places are not the other person's either, so only the routes that name none.
    let named = routes_of(&fixture, &goal).into_iter();
    for (method, path, body) in named.filter(|(_, _, body)| {
        body.as_ref()
            .is_none_or(|body| body.get("occurredAt").is_none())
    }) {
        let response = fixture.send(method, &path, OTHER_TOKEN, body).await;
        assert_error(&response, 404, "GOAL_NOT_FOUND");
    }
}

#[tokio::test]
async fn an_outage_is_a_503_on_every_route() {
    let fixture = Fixture::new();
    let mut routes = routes_of(&fixture, UNKNOWN_ID);
    routes.push(("GET", String::new(), None));
    routes.push(("POST", String::new(), Some(trip(&fixture.id(0)))));
    fixture.fakes.goals.outage.set(true);
    for (method, path, body) in routes {
        let response = fixture.send(method, &path, TOKEN, body).await;
        assert_error(&response, 503, "GOALS_UNAVAILABLE");
    }
}

#[test]
fn every_route_lists_its_own_codes_and_documents_their_statuses() {
    let fixture = Fixture::new();
    let document = fixture.app.openapi();
    assert_eq!(metadata_problems(document), Vec::<String>::new());
    let (one, field) = ("GOAL_NOT_FOUND", "VALIDATION_FAILED");
    let of_a_write = [
        field,
        one,
        "GOAL_CLOSED",
        "GOAL_PLACE_NOT_FOUND",
        "GOAL_PLACE_NOT_ALLOWED",
        "GOAL_MONEY_NOT_THERE",
        "GOAL_MONEY_OUT_OF_RANGE",
        "GOAL_PLACE_LIMIT_REACHED",
        "CONVERTED_AMOUNT_NOT_VALID",
        "CONTRIBUTION_DATE_NOT_VALID",
        "CONTRIBUTION_LIMIT_REACHED",
        "RECORD_ID_TAKEN",
        "RECORD_DELETED",
    ];
    let (get, post) = (HttpMethod::Get, HttpMethod::Post);
    let made = json!([
        "200", "201", "401", "403", "404", "409", "422", "429", "503"
    ]);
    for (path, method, mut own, statuses) in [
        (
            "",
            get.clone(),
            vec![field],
            json!(["200", "401", "403", "422", "429", "503"]),
        ),
        (
            "",
            post.clone(),
            vec![
                field,
                "GOAL_DATE_NOT_VALID",
                "GOAL_LIMIT_REACHED",
                "RECORD_ID_TAKEN",
                "RECORD_DELETED",
            ],
            json!(["200", "201", "401", "403", "409", "422", "429", "503"]),
        ),
        (
            "/{id}",
            get.clone(),
            vec![one],
            json!(["200", "401", "403", "404", "429", "503"]),
        ),
        (
            "/{id}",
            HttpMethod::Put,
            vec![
                field,
                one,
                "GOAL_CLOSED",
                "GOAL_DATE_NOT_VALID",
                "GOAL_LIMIT_REACHED",
            ],
            json!(["200", "401", "403", "404", "409", "422", "429", "503"]),
        ),
        (
            "/{id}/achieve",
            post.clone(),
            vec![one, "GOAL_CLOSED"],
            json!(["200", "401", "403", "404", "409", "429", "503"]),
        ),
        (
            "/{id}/close",
            post.clone(),
            vec![one],
            json!(["200", "401", "403", "404", "429", "503"]),
        ),
        (
            "/{id}/contributions",
            get,
            vec![field, one],
            json!(["200", "401", "403", "404", "422", "429", "503"]),
        ),
        (
            "/{id}/contributions",
            post.clone(),
            [&of_a_write[..], &["GOAL_ACHIEVED"]].concat(),
            made.clone(),
        ),
        ("/{id}/moves", post, of_a_write.to_vec(), made),
        (
            "/{id}/contributions/{contributionId}",
            HttpMethod::Delete,
            vec![
                one,
                "GOAL_CLOSED",
                "CONTRIBUTION_NOT_FOUND",
                "GOAL_MONEY_NOT_THERE",
                "GOAL_MONEY_OUT_OF_RANGE",
                "GOAL_PLACE_LIMIT_REACHED",
                "GOAL_LIMIT_REACHED",
            ],
            json!(["200", "401", "403", "404", "409", "429", "503"]),
        ),
    ] {
        own.extend([
            "GOALS_UNAVAILABLE",
            "PERMISSION_DENIED",
            "RATE_LIMITED",
            "TOKEN_EXPIRED",
            "UNAUTHENTICATED",
        ]);
        own.sort_unstable();
        let path = format!("/api/v1/goals{path}");
        let is_read = method == HttpMethod::Get;
        let operation = document.paths.get_path_operation(&path, method).unwrap();
        let operation = serde_json::to_value(operation).unwrap();
        let permission = if is_read { "goals:read" } else { "goals:write" };
        assert_eq!(operation["x-permission"], permission, "{path}");
        let mut codes: Vec<&str> = operation["x-error-codes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|code| code.as_str().unwrap())
            .collect();
        codes.sort_unstable();
        assert_eq!(codes, own, "{path}");
        let documented = operation["responses"].as_object().unwrap().keys();
        assert_eq!(json!(documented.collect::<Vec<_>>()), statuses, "{path}");
    }
}
