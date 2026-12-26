//! The routes of goals (BAR-50 spec), in-process through `TestClient`, on the app of `support`, with
//! a Postgres and a Valkey container of each test's own: a goal through its life, each write sent
//! again after it, what never changes in capital and budgets, the summary beside a currency without
//! a rate, another person's goals and places never reached, no route open to who has not signed in,
//! the size of the two large answers, and no name nor amount in any log.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use std::io;
use std::sync::{Arc, Mutex};

use barras_adapter_http::testing::TestRequest;
use barras_kernel::UserId;
use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::macros::datetime;
use tracing_subscriber::fmt::MakeWriter;

use support::{ANA, App, BEA, assert_error};

/// Noon of Thursday 15 January 2026 in Bogotá.
const NOW: OffsetDateTime = datetime!(2026-01-15 17:00 UTC);

const NO_ONE_S: &str = "0193a5b8-7c2e-7d4f-8a1b-000000000001";

/// The most a response's body may take, compressed (ADR-0014).
const BODY_BUDGET: usize = 64 * 1024;

async fn in_january() -> App {
    App::start_on(PostgresContainer::start().await, NOW).await
}

fn id_of(data: &Value) -> String {
    data["id"].as_str().unwrap().to_owned()
}

/// Opens an account that holds `balance`: the place it is.
async fn account(app: &App, token: &str, kind: &str, currency: &str, balance: &str) -> Value {
    let institution = (kind != "cash").then_some("nu");
    let body = json!({
        "name": "Cuenta", "kind": kind, "institution": institution, "currency": currency,
        "balance": balance
    });
    json!({ "accountId": id_of(&app.record(token, "/accounts", body).await) })
}

/// Opens a deposit of a bank that holds `value` pesos: the place it is.
async fn cdt(app: &App, token: &str, value: &str) -> Value {
    let body = json!({
        "name": "CDT", "class": "bank", "institution": "nu", "currency": "COP"
    });
    let id = id_of(&app.record(token, "/investments", body).await);
    let deposit = json!({
        "kind": "deposit", "occurredAt": "2026-01-10T12:30:00-05:00", "amount": value,
        "account": null
    });
    let movements = format!("/investments/{id}/movements");
    app.record(token, &movements, deposit).await;
    json!({ "investmentId": id })
}

fn goal(target: &str, currency: &str) -> Value {
    json!({ "name": "Viaje", "target": target, "currency": currency, "dueOn": "2026-03-10" })
}

fn contribution(kind: &str, amount: &str, place: &Value) -> Value {
    json!({
        "kind": kind, "amount": amount, "place": place,
        "occurredAt": "2026-01-14T12:30:00-05:00"
    })
}

/// A move under two new ids.
fn moved(app: &App, from: &Value, to: &Value, amount: &str) -> Value {
    let [take_back, add] = [(); 2].map(|()| id_of(&app.identified(json!({}))));
    json!({
        "takeBackId": take_back, "addId": add, "from": from, "to": to, "amount": amount,
        "occurredAt": "2026-01-14T12:30:00-05:00"
    })
}

fn with(mut body: Value, field: &str, value: impl Into<Value>) -> Value {
    body[field] = value.into();
    body
}

/// The data of the 200 that `body` is answered by `method` on `path`.
async fn done(app: &App, method: &str, path: &str, token: &str, body: Option<Value>) -> Value {
    let response = app.send(method, path, token, body).await;
    assert_eq!(response.status, 200, "{method} {path}: {}", response.json());
    response.json()["data"].take()
}

/// What the goal says of each place that holds its money: the amount, and whether it is covered.
fn held(goal: &Value) -> Vec<(String, bool)> {
    let places = goal["heldIn"].as_array().unwrap().iter();
    places
        .map(|one| {
            let amount = one["amount"].as_str().unwrap().to_owned();
            (amount, one["isCovered"].as_bool().unwrap())
        })
        .collect()
}

fn holds(expected: &[(&str, bool)]) -> Vec<(String, bool)> {
    let expected = expected.iter();
    expected
        .map(|(amount, is_covered)| ((*amount).to_owned(), *is_covered))
        .collect()
}

/// All that capital and budgets show of the person's money.
async fn money(app: &App, token: &str) -> Vec<Value> {
    let mut shown = Vec::new();
    for path in [
        "/accounts",
        "/investments",
        "/transactions",
        "/transfers",
        "/months?month=2026-01",
        "/budgets",
        "/dashboard",
    ] {
        shown.push(app.get(token, path).await);
    }
    shown
}

#[tokio::test]
async fn a_goal_from_its_first_money_to_its_end_and_every_write_sent_again_after_it() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let bank = account(&app, &ana, "bank", "COP", "500000").await;
    let dollars = account(&app, &ana, "cash", "USD", "100").await;
    let cdt = cdt(&app, &ana, "300000").await;
    let expense = json!({
        "accountId": bank["accountId"], "kind": "expense", "amount": "1000",
        "category": { "code": "dining" }, "occurredAt": "2026-01-10T12:00:00-05:00"
    });
    app.record(&ana, "/transactions", expense).await;
    let budget = json!({ "category": null, "period": "month", "limit": "5000", "currency": "COP" });
    app.post(&ana, "/budgets", budget).await;
    let before = money(&app, &ana).await;

    let new = app.identified(goal("100000", "COP"));
    let made = app.post(&ana, "/goals", new.clone()).await;
    assert_eq!(made["state"], "active");
    assert_eq!(made["monthly"], "33333.33");
    let path = format!("/goals/{}", id_of(&made));
    let (contributions, moves) = (format!("{path}/contributions"), format!("{path}/moves"));
    let mut sent = vec![("/goals".to_owned(), new)];

    let first = app.identified(contribution("add", "60000", &bank));
    let one = app.post(&ana, &contributions, first.clone()).await;
    assert_eq!(
        (&one["saved"], &one["percent"]),
        (&json!("60000.00"), &json!("60.00"))
    );
    assert_eq!(
        (&one["remaining"], &one["monthly"]),
        (&json!("40000.00"), &json!("13333.33"))
    );
    sent.push((contributions.clone(), first));

    let in_dollars = app.identified(contribution("add", "20000", &dollars));
    let bare = app
        .send("POST", &contributions, &ana, Some(in_dollars.clone()))
        .await;
    assert_error(&bare, 422, "CONVERTED_AMOUNT_NOT_VALID");
    let in_dollars = with(in_dollars, "placeAmount", "5");
    let two = app.post(&ana, &contributions, in_dollars.clone()).await;
    assert_eq!(held(&two), holds(&[("60000.00", true), ("20000.00", true)]));
    assert_eq!(two["heldIn"][1]["placeAmount"], "5.00");
    sent.push((contributions.clone(), in_dollars));

    let move_it = with(moved(&app, &dollars, &cdt, "20000"), "fromAmount", "5");
    let after = app.post(&ana, &moves, move_it.clone()).await;
    assert_eq!(after["saved"], "80000.00");
    assert_eq!(
        after["heldIn"][1]["place"]["investmentId"],
        cdt["investmentId"]
    );
    sent.push((moves.clone(), move_it));

    let last = app.identified(contribution("add", "20000", &bank));
    let achieved = app.post(&ana, &contributions, last.clone()).await;
    assert_eq!(achieved["state"], "achieved");
    assert_eq!(achieved["achievedAt"], "2026-01-15T17:00:00.000Z");
    assert_eq!(
        (&achieved["achievedByHand"], &achieved["tookDays"]),
        (&json!(false), &json!(0))
    );
    sent.push((contributions.clone(), last));
    let more = app.identified(contribution("add", "1", &bank));
    let more = app.send("POST", &contributions, &ana, Some(more)).await;
    assert_error(&more, 409, "GOAL_ACHIEVED");

    let back = app.identified(contribution("take_back", "80000", &bank));
    let taken = app.post(&ana, &contributions, back.clone()).await;
    assert_eq!(
        (&taken["state"], &taken["saved"]),
        (&json!("achieved"), &json!("20000.00"))
    );
    sent.push((contributions.clone(), back));
    let beyond = app.identified(contribution("take_back", "0.01", &bank));
    let beyond = app.send("POST", &contributions, &ana, Some(beyond)).await;
    assert_error(&beyond, 409, "GOAL_MONEY_NOT_THERE");

    assert_eq!(money(&app, &ana).await, before, "a goal moves no money");

    // The place of what is left is emptied and archived: it covers nothing, and takes no more.
    let withdrawal = json!({
        "kind": "withdrawal", "occurredAt": "2026-01-11T12:30:00-05:00", "amount": "300000",
        "account": null
    });
    let movements = format!(
        "/investments/{}/movements",
        cdt["investmentId"].as_str().unwrap()
    );
    app.record(&ana, &movements, withdrawal).await;
    let archive = format!(
        "/investments/{}/archive",
        cdt["investmentId"].as_str().unwrap()
    );
    assert_eq!(app.send("POST", &archive, &ana, None).await.status, 200);
    let uncovered = app.get(&ana, &path).await;
    assert_eq!(held(&uncovered), holds(&[("20000.00", false)]));
    let into_it = moved(&app, &bank, &cdt, "1");
    let refused = app.send("POST", &moves, &ana, Some(into_it)).await;
    assert_error(&refused, 404, "GOAL_PLACE_NOT_FOUND");
    let rest = app.identified(contribution("take_back", "20000", &cdt));
    let empty = app.post(&ana, &contributions, rest.clone()).await;
    assert_eq!(
        (&empty["saved"], &empty["heldIn"]),
        (&json!("0.00"), &json!([]))
    );
    sent.push((contributions.clone(), rest));

    let close = format!("{path}/close");
    for _ in 0..2 {
        assert_eq!(done(&app, "POST", &close, &ana, None).await, Value::Null);
    }
    let closed = app.get(&ana, &path).await;
    assert_eq!(closed["state"], "closed");
    let listed = app.get(&ana, "/goals?state=closed").await;
    assert_eq!(listed["items"], json!([closed]));
    for state in ["active", "achieved"] {
        let listed = app.get(&ana, &format!("/goals?state={state}")).await;
        assert_eq!(listed["items"], json!([]), "{state}");
    }

    // Each is still a repeat, though the goal is closed and a place it names is archived.
    let kept = app.get(&ana, &contributions).await;
    assert_eq!(kept["items"].as_array().unwrap().len(), 7);
    for (path, body) in sent {
        assert_eq!(done(&app, "POST", &path, &ana, Some(body)).await, closed);
    }
    assert_eq!(app.get(&ana, &contributions).await, kept);
    let new = app.identified(contribution("take_back", "1", &bank));
    let refused = app.send("POST", &contributions, &ana, Some(new)).await;
    assert_error(&refused, 409, "GOAL_CLOSED");
}

#[tokio::test]
async fn an_edit_a_hand_and_a_deletion_change_the_state_and_a_deleted_record_is_not_made_again() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let cash = account(&app, &ana, "cash", "COP", "100").await;
    let other = account(&app, &ana, "cash", "COP", "0").await;
    let made = app.record(&ana, "/goals", goal("100", "COP")).await;
    let path = format!("/goals/{}", id_of(&made));
    let contributions = format!("{path}/contributions");
    let add = app.identified(contribution("add", "50", &cash));
    app.post(&ana, &contributions, add.clone()).await;

    let edit = |target: &str| json!({ "name": "Moto", "target": target, "dueOn": null });
    let reached = done(&app, "PUT", &path, &ana, Some(edit("50"))).await;
    assert_eq!(
        (&reached["name"], &reached["state"]),
        (&json!("Moto"), &json!("achieved"))
    );
    let raised = done(&app, "PUT", &path, &ana, Some(edit("200"))).await;
    assert_eq!(
        (&raised["state"], &raised["achievedAt"]),
        (&json!("active"), &Value::Null)
    );
    let achieve = format!("{path}/achieve");
    let by_hand = done(&app, "POST", &achieve, &ana, None).await;
    assert_eq!(by_hand["achievedByHand"], true);
    assert_eq!(done(&app, "POST", &achieve, &ana, None).await, by_hand);

    let body = moved(&app, &cash, &other, "20");
    let half = body["addId"].as_str().unwrap().to_owned();
    let after = app.post(&ana, &format!("{path}/moves"), body.clone()).await;
    assert_eq!(held(&after), holds(&[("30.00", true), ("20.00", false)]));
    let undone = done(
        &app,
        "DELETE",
        &format!("{contributions}/{half}"),
        &ana,
        None,
    )
    .await;
    assert_eq!(held(&undone), holds(&[("50.00", true)]));
    let again = app
        .send("POST", &format!("{path}/moves"), &ana, Some(body))
        .await;
    assert_error(&again, 409, "RECORD_DELETED");

    let first = format!("{contributions}/{}", id_of(&add));
    let left = done(&app, "DELETE", &first, &ana, None).await;
    assert_eq!(
        (&left["saved"], &left["state"]),
        (&json!("0.00"), &json!("achieved"))
    );
    let again = app.send("DELETE", &first, &ana, None).await;
    assert_error(&again, 404, "CONTRIBUTION_NOT_FOUND");
    let again = app.send("POST", &contributions, &ana, Some(add)).await;
    assert_error(&again, 409, "RECORD_DELETED");
}

#[tokio::test]
async fn what_a_body_gets_wrong_is_told_on_its_field_or_by_its_code() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let cash = account(&app, &ana, "cash", "COP", "100").await;
    let card = account(&app, &ana, "credit_card", "COP", "0").await;
    let made = app.record(&ana, "/goals", goal("100", "COP")).await;
    let path = format!("/goals/{}", id_of(&made));
    let (contributions, moves) = (format!("{path}/contributions"), format!("{path}/moves"));
    let add = app.identified(contribution("add", "1", &cash));
    let move_it = moved(&app, &cash, &card, "1");
    let both = json!({ "accountId": cash["accountId"], "investmentId": NO_ONE_S });
    let same_ids = with(move_it.clone(), "addId", move_it["takeBackId"].clone());
    for (path, body, field) in [
        ("/goals", app.identified(goal("0", "COP")), "target"),
        ("/goals", with(goal("1", "COP"), "id", NO_ONE_S), "id"),
        (&contributions, with(add.clone(), "id", NO_ONE_S), "id"),
        (&contributions, with(add.clone(), "place", both), "place"),
        (&moves, with(move_it.clone(), "addId", NO_ONE_S), "addId"),
        (&moves, same_ids, "addId"),
        (&moves, with(move_it.clone(), "to", cash.clone()), "to"),
    ] {
        let refused = app.send("POST", path, &ana, Some(body)).await;
        assert_error(&refused, 422, "VALIDATION_FAILED");
        let fields = refused.json()["error"]["fields"].to_string();
        assert!(
            fields.contains(&format!("\"{field}\"")),
            "{field}: {fields}"
        );
    }
    let today = with(app.identified(goal("1", "COP")), "dueOn", "2026-01-15");
    let tomorrow = with(add.clone(), "occurredAt", "2026-01-16T00:00:00Z");
    for (path, body, code) in [
        ("/goals", today, "GOAL_DATE_NOT_VALID"),
        (&contributions, tomorrow, "CONTRIBUTION_DATE_NOT_VALID"),
        (
            &contributions,
            with(add, "place", card),
            "GOAL_PLACE_NOT_ALLOWED",
        ),
        (&moves, move_it, "GOAL_PLACE_NOT_ALLOWED"),
    ] {
        let refused = app.send("POST", path, &ana, Some(body)).await;
        assert_error(&refused, 422, code);
    }
    let refused = app.send("GET", "/goals?state=paused", &ana, None).await;
    assert_error(&refused, 422, "VALIDATION_FAILED");
}

#[tokio::test]
async fn the_summary_says_apart_a_goal_whose_currency_has_no_rate() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let pesos = account(&app, &ana, "cash", "COP", "100000").await;
    let made = app.record(&ana, "/goals", goal("80000", "COP")).await;
    let path = format!("/goals/{}/contributions", id_of(&made));
    let add = contribution("add", "20000", &pesos);
    app.record(&ana, &path, add).await;
    app.record(&ana, "/goals", goal("50", "VES")).await;

    // The dollar, which the person sees their money in, has no rate yet.
    let blank = app.get(&ana, "/goals").await;
    assert_eq!(blank["summary"]["count"], 2);
    assert_eq!(blank["summary"]["currency"], "USD");
    assert_eq!(blank["summary"]["sums"], Value::Null);
    assert_eq!(blank["sources"], json!([]));

    app.postgres.psql(
        "INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at) \
         VALUES ('USD', '2026-01-15', 4000, 'datos_gov_co', now())",
    );
    let shown = app.get(&ana, "/goals").await;
    let expected = json!({
        "count": 2,
        "currency": "USD",
        "sums": { "saved": "5.00", "targets": "20.00", "percent": "25.00" },
        "unconverted": [{ "currency": "VES", "saved": "0.00", "targets": "50.00" }]
    });
    assert_eq!(shown["summary"], expected);
    assert_eq!(shown["sources"].as_array().unwrap().len(), 1);
}

// The status, the code and the message of each answer are the ones an id no one has gets.
#[tokio::test]
async fn what_is_another_person_s_answers_as_what_does_not_exist_by_path_and_body() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let theirs = account(&app, &ana, "cash", "COP", "100").await;
    let their_cdt = cdt(&app, &ana, "100").await;
    let their_goal = id_of(&app.record(&ana, "/goals", goal("100", "COP")).await);
    let add = app.identified(contribution("add", "10", &theirs));
    let contributions = format!("/goals/{their_goal}/contributions");
    app.post(&ana, &contributions, add.clone()).await;
    let their_contribution = id_of(&add);
    let mine = account(&app, &bea, "cash", "COP", "100").await;
    let my_goal = id_of(&app.record(&bea, "/goals", goal("100", "COP")).await);
    let set_aside = app.identified(contribution("add", "10", &mine));
    app.post(&bea, &format!("/goals/{my_goal}/contributions"), set_aside)
        .await;
    let (their_account, their_cdt) = (
        theirs["accountId"].as_str().unwrap(),
        their_cdt["investmentId"].as_str().unwrap(),
    );
    let (in_account, in_cdt) = (
        json!({ "accountId": "{id}" }),
        json!({ "investmentId": "{id}" }),
    );
    let edit = json!({ "name": "Moto", "target": "1", "dueOn": null });
    let record = |place: &Value| Some(app.identified(contribution("add", "1", place)));
    let (record_path, move_path) = (
        format!("/goals/{my_goal}/contributions"),
        format!("/goals/{my_goal}/moves"),
    );
    let goal_code = "GOAL_NOT_FOUND";
    let place_code = "GOAL_PLACE_NOT_FOUND";
    let one_of_mine = format!("/goals/{my_goal}/contributions/{{id}}");
    let elsewhere = account(&app, &bea, "cash", "COP", "0").await;
    let (goal, given) = (their_goal.as_str(), their_contribution.as_str());

    for (id, code, method, path, body) in [
        (goal, goal_code, "GET", "/goals/{id}", None),
        (goal, goal_code, "PUT", "/goals/{id}", Some(edit)),
        (goal, goal_code, "POST", "/goals/{id}/achieve", None),
        (goal, goal_code, "POST", "/goals/{id}/close", None),
        (goal, goal_code, "GET", "/goals/{id}/contributions", None),
        (
            goal,
            goal_code,
            "POST",
            "/goals/{id}/contributions",
            record(&mine),
        ),
        (
            goal,
            goal_code,
            "POST",
            "/goals/{id}/moves",
            Some(moved(&app, &mine, &elsewhere, "1")),
        ),
        (
            given,
            "CONTRIBUTION_NOT_FOUND",
            "DELETE",
            &one_of_mine,
            None,
        ),
        (
            their_account,
            place_code,
            "POST",
            &record_path,
            record(&in_account),
        ),
        (their_cdt, place_code, "POST", &record_path, record(&in_cdt)),
        (
            their_account,
            place_code,
            "POST",
            &move_path,
            Some(moved(&app, &mine, &in_account, "1")),
        ),
        (
            their_cdt,
            place_code,
            "POST",
            &move_path,
            Some(moved(&app, &in_cdt, &mine, "1")),
        ),
    ] {
        let mut answers = Vec::new();
        for id in [id, NO_ONE_S] {
            let body = body.as_ref().map(|body: &Value| {
                serde_json::from_str(&body.to_string().replace("{id}", id)).unwrap()
            });
            let answer = app
                .send(method, &path.replace("{id}", id), &bea, body)
                .await;
            assert_error(&answer, 404, code);
            answers.push(answer.json());
        }
        assert_eq!(answers[0], answers[1], "{method} {path}");
    }
    let path = format!("/goals/{their_goal}/contributions/{their_contribution}");
    let refused = app.send("DELETE", &path, &bea, None).await;
    assert_error(&refused, 404, "GOAL_NOT_FOUND");
    let kept = app.get(&ana, &format!("/goals/{their_goal}")).await;
    assert_eq!(
        (&kept["name"], &kept["saved"]),
        (&json!("Viaje"), &json!("10.00"))
    );
    assert_eq!(
        app.get(&bea, "/goals").await["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

// Every role holds both permissions, so none is answered `PERMISSION_DENIED`: the tests of the HTTP
// adapter hold that each route asks for its own.
#[tokio::test]
async fn no_route_answers_who_has_not_signed_in() {
    let app = in_january().await;
    for (method, path) in [
        ("GET", ""),
        ("POST", ""),
        ("GET", "/{id}"),
        ("PUT", "/{id}"),
        ("POST", "/{id}/achieve"),
        ("POST", "/{id}/close"),
        ("GET", "/{id}/contributions"),
        ("POST", "/{id}/contributions"),
        ("DELETE", "/{id}/contributions/{id}"),
        ("POST", "/{id}/moves"),
    ] {
        let path = format!("/api/v1/goals{}", path.replace("{id}", NO_ONE_S));
        let answer = app.client.send(TestRequest::new(method, &path)).await;
        assert_eq!(answer.status, 401, "{method} {path}");
    }
}

/// `body` under a new id as random as a device's, which compresses less than those of `uuid_at`.
fn at_random(app: &App, body: Value) -> Value {
    let (at, random) = (
        id_of(&app.identified(json!({}))),
        UserId::generate().to_string(),
    );
    with(body, "id", format!("{}{}", &at[..15], &random[15..]))
}

/// The compressed size of the 200 that a read of `path` is answered.
async fn compressed(app: &App, token: &str, path: &str) -> usize {
    let request = TestRequest::new("GET", &format!("/api/v1{path}"))
        .header("authorization", &format!("Bearer {token}"))
        .header("accept-encoding", "gzip");
    let response = app.client.send(request).await;
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-encoding"), Some("gzip"));
    response.bytes().len()
}

/// 49 goals like the only one there is, with its contributions, each of another amount. Written in
/// the database: a person makes at most 120 writes a minute (ADR-0062).
const FORTY_NINE_MORE: &str = "
WITH numbers AS MATERIALIZED (
    SELECT n, uuidv7() AS id FROM generate_series(1, 49) n
), made AS (
    INSERT INTO barras.goals (id, user_id, name, target, currency, due_on, achieved_by_hand,
                              created_at, updated_at)
    SELECT numbers.id, user_id, rtrim(name, '0') || n, target, currency, due_on, achieved_by_hand,
           created_at + n * interval '1 second', updated_at
    FROM barras.goals CROSS JOIN numbers
)
INSERT INTO barras.goal_contributions (id, user_id, goal_id, kind, amount, account_id, occurred_at,
                                       created_at)
SELECT uuidv7(), user_id, numbers.id, kind, amount + n * 37, account_id, occurred_at, created_at
FROM barras.goal_contributions CROSS JOIN numbers";

#[tokio::test]
async fn fifty_goals_in_twenty_places_each_and_a_page_of_contributions_stay_within_the_budget() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let mut places = Vec::new();
    for _ in 0..20 {
        places.push(account(&app, &ana, "cash", "COP", "1000000").await);
    }
    let name = "Una meta de sesenta letras, que es lo más que lleva una: 0";
    let new = with(goal("987654321.09", "COP"), "name", name);
    let made = app.post(&ana, "/goals", at_random(&app, new)).await;
    let path = format!("/goals/{}/contributions", id_of(&made));
    for (nth, place) in places.iter().enumerate() {
        let amount = format!("{}.{:02}", 1000 + nth * 101, nth * 5);
        let add = at_random(&app, contribution("add", &amount, place));
        app.post(&ana, &path, add).await;
    }
    app.postgres.psql(FORTY_NINE_MORE);
    // The page of the first goal is filled to its 50.
    for nth in 0..35 {
        let place = &places[nth % places.len()];
        let amount = format!("{}.13", 200 + nth * 17);
        let add = at_random(&app, contribution("add", &amount, place));
        app.post(&ana, &path, add).await;
    }
    let listed = app.get(&ana, "/goals").await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 50);
    assert_eq!(listed["items"][49]["heldIn"].as_array().unwrap().len(), 20);
    assert_eq!(listed["nextCursor"], Value::Null);
    let page = app.get(&ana, &path).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 50);
    let next = format!("{path}?cursor={}", page["nextCursor"].as_str().unwrap());
    let rest = app.get(&ana, &next).await;
    assert_eq!(rest["items"].as_array().unwrap().len(), 5);

    for path in ["/goals", &path] {
        let size = compressed(&app, &ana, path).await;
        assert!(size < BODY_BUDGET, "{path}: {size}");
    }
}

/// Where the logs of one test go.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl io::Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'writer> MakeWriter<'writer> for Capture {
    type Writer = Self;

    fn make_writer(&'writer self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn no_name_nor_amount_is_in_any_log_whatever_becomes_of_the_request() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let cash = account(&app, &ana, "cash", "COP", "0").await;
    let dollars = account(&app, &ana, "cash", "USD", "0").await;
    let capture = Capture::default();
    // The default of this thread alone, where the test's runtime runs every task.
    let logging = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .json()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(capture.clone())
            .finish(),
    );

    let new = with(goal("7654321.09", "COP"), "name", "Regalo secreto");
    let made = app.record(&ana, "/goals", new.clone()).await;
    let path = format!("/goals/{}", id_of(&made));
    let (contributions, moves) = (format!("{path}/contributions"), format!("{path}/moves"));
    let add = contribution("add", "7654320.09", &cash);
    app.record(&ana, &contributions, add.clone()).await;
    let body = with(
        moved(&app, &cash, &dollars, "7654320.09"),
        "toAmount",
        "8765432.10",
    );
    app.post(&ana, &moves, body).await;
    app.get(&ana, "/goals").await;
    app.get(&ana, &path).await;
    app.get(&ana, &contributions).await;
    let edit = json!({ "name": "Regalo secreto", "target": "7654322.09", "dueOn": null });
    done(&app, "PUT", &path, &ana, Some(edit)).await;
    for (path, body) in [
        (
            "/goals",
            with(new.clone(), "name", "Regalo secreto\nde Ana"),
        ),
        ("/goals", with(new.clone(), "target", "7654321.099")),
        ("/goals", with(new.clone(), "currency", "secreto")),
        (&contributions, with(add.clone(), "kind", "secreto")),
        (
            &contributions,
            contribution("take_back", "7654321.09", &cash),
        ),
        (&contributions, with(add, "placeAmount", "7654321.09")),
    ] {
        let refused = app
            .send("POST", path, &ana, Some(app.identified(body)))
            .await;
        assert!(refused.status >= 400, "{path}: {}", refused.status);
        let answer = refused.json().to_string();
        assert!(
            !answer.contains("7654321") && !answer.contains("Regalo"),
            "{answer}"
        );
    }
    // A refused write rolls back in a task of this thread, which psql blocks: until it has, its lock
    // on the table would keep the rename waiting for good.
    let open = "SELECT count(*) FROM pg_stat_activity WHERE state LIKE 'idle in transaction%'";
    while app.postgres.psql(open) != "0" {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    app.postgres
        .psql("ALTER TABLE barras.goals RENAME TO hidden");
    let failed = app
        .send("POST", "/goals", &ana, Some(app.identified(new)))
        .await;
    assert_error(&failed, 503, "GOALS_UNAVAILABLE");
    let failed = app.send("GET", "/goals", &ana, None).await;
    assert_error(&failed, 503, "GOALS_UNAVAILABLE");
    drop(logging);

    let logged = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(logged.contains("request failed"), "{logged}");
    // Up to their point: a duration in milliseconds may hold a few of their digits.
    for secret in [
        "secreto", "Regalo", "7654320.", "7654321.", "7654322.", "8765432.",
    ] {
        assert!(!logged.contains(secret), "{secret}: {logged}");
    }
}
