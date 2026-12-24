//! The routes of categories (BAR-43 spec §3.4, §3.14), on the fixture of the parent: the codes
//! everyone has beside the person's own, each of the module's codes at its status, and no log line
//! that holds the name a person wrote.

use barras_capital::domain::limits::CATEGORY_LIMIT;
use serde_json::{Value, json};

use super::{
    Fixture, IS_NOT_ACCEPTED, IS_NOT_VALID, IS_REQUIRED, OTHER_TOKEN, TOKEN, UNKNOWN_ID,
    assert_error, assert_fields, send_logged_json,
};
use crate::testing::TestResponse;

const PATH: &str = "/api/v1/categories";

impl Fixture {
    async fn categories(&self) -> TestResponse {
        self.send("GET", PATH, None).await
    }

    async fn add(&self, body: Value) -> TestResponse {
        self.send("POST", PATH, Some(body)).await
    }

    async fn rename(&self, id: &str, body: Value) -> TestResponse {
        self.send("PUT", &format!("{PATH}/{id}"), Some(body)).await
    }

    async fn retire(&self, id: &str) -> TestResponse {
        self.send("POST", &format!("{PATH}/{id}/archive"), None)
            .await
    }

    /// Creates the category, and answers its id.
    async fn added(&self, kind: &str, name: &str) -> String {
        let response = self.add(category(kind, name)).await;
        assert_eq!(response.status, 201, "{}", response.json());
        response.json()["data"]["id"].as_str().unwrap().to_owned()
    }
}

fn category(kind: &str, name: &str) -> Value {
    json!({ "kind": kind, "name": name })
}

#[tokio::test]
async fn the_list_answers_the_codes_by_kind_and_the_person_s_own_the_archived_marked() {
    let fixture = Fixture::new();
    let archived = fixture.added("expense", "Mascotas").await;
    let kept = fixture.added("income", "Arriendos").await;
    assert_eq!(fixture.retire(&archived).await.status, 200);
    let others = Fixture::request(
        "POST",
        PATH,
        OTHER_TOKEN,
        Some(category("expense", "Regalos")),
    );
    assert_eq!(fixture.client.send(others).await.status, 201);

    let response = fixture.categories().await;

    assert_eq!(response.status, 200);
    let mut data = response.json()["data"].take();
    // Created at one time, so they come in the order of their ids.
    let own = data["own"].as_array_mut().unwrap();
    own.sort_by_key(|own| own["archived"].as_bool());
    assert_eq!(
        data,
        json!({
            "defaults": {
                "income": ["salary", "freelance", "sales", "gift", "other"],
                "expense": [
                    "housing", "utilities", "groceries", "dining", "transport",
                    "internet_and_phone", "health", "education", "leisure", "debt",
                    "subscriptions", "insurance", "other"
                ]
            },
            "own": [
                { "id": kept, "kind": "income", "name": "Arriendos", "archived": false },
                { "id": archived, "kind": "expense", "name": "Mascotas", "archived": true }
            ]
        })
    );
}

#[tokio::test]
async fn a_create_answers_201_and_a_rename_200_with_the_category() {
    let fixture = Fixture::new();

    let created = fixture.add(category("expense", " Mascotas ")).await;

    assert_eq!(created.status, 201);
    let id = created.json()["data"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        created.json()["data"],
        json!({ "id": id, "kind": "expense", "name": "Mascotas", "archived": false })
    );
    let renamed = fixture.rename(&id, json!({ "name": "Perros" })).await;
    assert_eq!(renamed.status, 200);
    assert_eq!(
        renamed.json()["data"],
        json!({ "id": id, "kind": "expense", "name": "Perros", "archived": false })
    );
}

#[tokio::test]
async fn an_archive_answers_200_with_no_data_and_frees_the_name() {
    let fixture = Fixture::new();
    let id = fixture.added("expense", "Mascotas").await;

    let response = fixture.retire(&id).await;

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"], Value::Null);
    fixture.added("expense", "mascotas").await;
}

#[tokio::test]
async fn each_field_that_breaks_its_rule_is_named_at_once() {
    let fixture = Fixture::new();
    let id = fixture.added("expense", "Mascotas").await;

    let response = fixture
        .add(json!({ "kind": "transfer", "name": "a".repeat(65) }))
        .await;
    assert_fields(
        &response,
        &json!({ "kind": [IS_NOT_ACCEPTED], "name": [IS_NOT_VALID] }),
    );
    let response = fixture.add(json!({ "name": "Regalos" })).await;
    assert_fields(&response, &json!({ "kind": [IS_REQUIRED] }));
    let response = fixture.rename(&id, json!({ "name": "   " })).await;
    assert_fields(&response, &json!({ "name": [IS_NOT_VALID] }));
    // The kind is fixed, so a rename that carries one is refused, never ignored.
    let response = fixture.rename(&id, category("income", "Perros")).await;
    assert_error(&response, 400, "MALFORMED_REQUEST");
}

#[tokio::test]
async fn a_name_taken_in_another_case_answers_a_conflict_on_a_create_and_a_rename() {
    let fixture = Fixture::new();
    fixture.added("expense", "Café").await;
    let other = fixture.added("expense", "Regalos").await;

    let create = fixture.add(category("expense", "CAFÉ")).await;
    let rename = fixture.rename(&other, json!({ "name": "café" })).await;

    assert_error(&create, 409, "CATEGORY_NAME_TAKEN");
    assert_error(&rename, 409, "CATEGORY_NAME_TAKEN");
}

#[tokio::test]
async fn a_category_past_the_limit_answers_a_conflict() {
    let fixture = Fixture::new();
    for n in 0..CATEGORY_LIMIT {
        fixture.added("expense", &format!("Categoría {n}")).await;
    }

    let response = fixture.add(category("income", "Otra")).await;

    assert_error(&response, 409, "CATEGORY_LIMIT_REACHED");
}

#[tokio::test]
async fn an_id_that_names_no_active_category_of_the_person_answers_not_found() {
    let fixture = Fixture::new();
    let body = category("expense", "Mascotas");
    let others = Fixture::request("POST", PATH, OTHER_TOKEN, Some(body));
    let response = fixture.client.send(others).await;
    let others_id = response.json()["data"]["id"].as_str().unwrap().to_owned();
    let archived = fixture.added("expense", "Mascotas").await;
    assert_eq!(fixture.retire(&archived).await.status, 200);

    for id in [UNKNOWN_ID, others_id.as_str(), archived.as_str()] {
        let rename = fixture.rename(id, json!({ "name": "Mía" })).await;
        let archive = fixture.retire(id).await;

        assert_error(&rename, 404, "CATEGORY_NOT_FOUND");
        assert_error(&archive, 404, "CATEGORY_NOT_FOUND");
    }
}

#[tokio::test]
async fn every_route_answers_unavailable_while_the_store_is_down() {
    let fixture = Fixture::new();
    fixture.fakes.categories.outage.set(true);

    for response in [
        fixture.categories().await,
        fixture.add(category("expense", "Mascotas")).await,
        fixture.rename(UNKNOWN_ID, json!({ "name": "Mía" })).await,
        fixture.retire(UNKNOWN_ID).await,
    ] {
        assert_error(&response, 503, "CAPITAL_UNAVAILABLE");
    }
}

#[tokio::test]
async fn no_log_line_holds_the_name_of_a_category_taken_or_refused() {
    let fixture = Fixture::new();
    let long = format!("Mascotas{}", "a".repeat(64));

    for (name, status) in [("Mascotas", 201), ("Mascotas", 409), (long.as_str(), 422)] {
        let body = category("expense", name);
        let request = Fixture::request("POST", PATH, TOKEN, Some(body));
        let (response, lines) = send_logged_json(&fixture.client, request).await;

        assert_eq!(response.status, status);
        assert!(!lines.is_empty());
        for line in &lines {
            assert!(!line.to_string().contains("Mascotas"), "{line}");
        }
    }
}
