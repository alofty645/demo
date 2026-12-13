//! Commentary blocks (`note` dashboard items): live values, RAG rules, versions.
mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

/// Parts (3, one Released) and Tests (two failed, one passed).
async fn setup(app: &axum::Router) {
    create_type(
        app,
        "Parts",
        "PRT",
        json!([
            { "name": "Name", "data_type": "text" },
            { "name": "Weight", "data_type": "number" }
        ]),
    )
    .await;
    let mut first = None;
    for (name, w) in [("Bolt", 2.0), ("Nut", 1.0), ("Washer", 0.5)] {
        let item = create_item(
            app,
            "parts",
            None,
            json!({ "properties": { "name": name, "weight": w } }),
        )
        .await;
        first.get_or_insert(item);
    }
    let (status, body) = submit_and_release(app, id(first.as_ref().unwrap())).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    create_type(
        app,
        "Tests",
        "TST",
        json!([
            { "name": "Name", "data_type": "text" },
            { "name": "Result", "data_type": "enum", "config": { "options": ["Pass", "Fail"] } }
        ]),
    )
    .await;
    for (name, result) in [("Burst", "Fail"), ("Leak", "Fail"), ("Flow", "Pass")] {
        create_item(
            app,
            "tests",
            None,
            json!({ "properties": { "name": name, "result": result } }),
        )
        .await;
    }
}

fn note() -> Value {
    json!({
        "title": "Pump skid status",
        "kind": "note",
        "config": {
            "text": "{released} of parts released, {failed} tests failed, {weight} total.",
            "values": [
                { "name": "released", "table": "parts", "measure": "percent",
                  "filters": [{ "column": "lifecycle_state", "values": ["Released"] }] },
                { "name": "failed", "table": "tests", "measure": "count",
                  "filters": [{ "column": "result", "values": ["Fail"] }] },
                { "name": "weight", "table": "parts", "measure": "sum", "value_field": "weight", "places": 1 }
            ],
            "rag_rules": [
                { "value": "failed", "operator": "gt", "threshold": 5, "color": "red" },
                { "value": "failed", "operator": "gt", "threshold": 0, "color": "amber" }
            ],
            "default_color": "green"
        }
    })
}

fn note_of(dashboard: &Value) -> &Value {
    dashboard["charts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "note")
        .expect("a note")
}

#[sqlx::test(migrations = "./migrations")]
async fn note_values_and_rag(pool: PgPool) {
    let app = build_router(pool);
    setup(&app).await;
    let (status, chart) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/dashboard/charts",
        Some(PRIYA),
        Some(note()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", chart);

    let dash = get(&app, "/api/item-types/parts/dashboard").await;
    let data = &note_of(&dash)["data"];
    assert_eq!(data["values"]["released"]["display"], "33%");
    assert_eq!(data["values"]["failed"]["value"], 2.0);
    assert_eq!(data["values"]["weight"]["display"], "3.5");
    assert_eq!(data["rag"]["color"], "amber");
    assert_eq!(data["rag"]["rule"], 1);
    assert_eq!(data["updated_by"], "Priya Shah");

    // Dashboard filters narrow values over the dashboard's own table only
    let filters = urlencode(r#"[{"column":"lifecycle_state","values":["Draft"]}]"#);
    let dash = get(
        &app,
        &format!("/api/item-types/parts/dashboard?filters={}", filters),
    )
    .await;
    let data = &note_of(&dash)["data"];
    assert_eq!(data["values"]["released"]["display"], "0%");
    assert_eq!(data["values"]["failed"]["value"], 2.0);

    // The same note on a shared dashboard
    let (_, shared) = send(
        &app,
        Method::POST,
        "/api/dashboards",
        None,
        Some(json!({ "name": "Exec summary" })),
    )
    .await;
    let mut body = note();
    body["table"] = json!("parts");
    let (status, added) = send(
        &app,
        Method::POST,
        &format!("/api/dashboards/{}/charts", id(&shared)),
        None,
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", added);
    let dash = get(&app, &format!("/api/dashboards/{}", id(&shared))).await;
    assert_eq!(note_of(&dash)["data"]["rag"]["color"], "amber");
}

#[sqlx::test(migrations = "./migrations")]
async fn note_validation(pool: PgPool) {
    let app = build_router(pool);
    setup(&app).await;
    let post = |body: Value| {
        let app = app.clone();
        async move {
            send(
                &app,
                Method::POST,
                "/api/item-types/parts/dashboard/charts",
                None,
                Some(body),
            )
            .await
        }
    };
    let mut bad = note();
    bad["config"]["text"] = json!("{missing} parts");
    let (status, body) = post(bad).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body["error"]["details"]["text"].is_string());

    let mut bad = note();
    bad["config"]["values"][1]["table"] = json!("nope");
    let (status, body) = post(bad).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body["error"]["details"]["values.1.table"].is_string(),
        "{}",
        body
    );

    let mut bad = note();
    bad["config"]["values"][2]["value_field"] = json!("name");
    let (status, _) = post(bad).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let mut bad = note();
    bad["config"]["rag_rules"][0]["color"] = json!("purple");
    let (status, body) = post(bad).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body["error"]["details"]["rag_rules.0.color"].is_string());

    let mut bad = note();
    bad["config"]["values"][0]["name"] = json!("Released %");
    let (status, _) = post(bad).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn note_versions_and_preview(pool: PgPool) {
    let app = build_router(pool);
    setup(&app).await;
    let (_, chart) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/dashboard/charts",
        Some(SAM),
        Some(note()),
    )
    .await;
    let mut edit = note();
    edit["config"]["text"] = json!("Supplier late. {failed} tests failed.");
    let (status, _) = send(
        &app,
        Method::PATCH,
        &format!("/api/item-types/parts/dashboard/charts/{}", id(&chart)),
        Some(ALEX),
        Some(edit),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let versions = get(
        &app,
        &format!("/api/dashboard-notes/{}/versions", id(&chart)),
    )
    .await;
    let versions = versions.as_array().unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0]["saved_by"], "Alex Chen");
    assert!(versions[0]["text"]
        .as_str()
        .unwrap()
        .starts_with("Supplier late"));
    assert_eq!(versions[1]["saved_by"], "Sam Lee");

    // Preview works out values for an unsaved note
    let input = note();
    let (status, preview) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/dashboard/preview",
        None,
        Some(json!({ "kind": "note", "config": input["config"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", preview);
    assert_eq!(preview["data"]["values"]["failed"]["display"], "2");
    assert!(preview["data"]["updated_by"].is_null());
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect()
}
