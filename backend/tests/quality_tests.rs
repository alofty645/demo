mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

fn table<'a>(body: &'a Value, slug: &str) -> &'a Value {
    body["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["slug"] == slug)
        .unwrap()
}

/// Suppliers (one will go Obsolete) and Parts with a required name,
/// unique serial, weight 0-500, DWG-#### drawing and a supplier link.
async fn quality_fixture(pool: PgPool) -> (axum::Router, Value) {
    let app = build_router(pool);
    let suppliers = create_table(
        &app,
        json!({ "name": "Suppliers", "id_mode": "user", "fields": [{ "name": "Name", "data_type": "text" }] }),
    )
    .await;
    let old = create_record(
        &app,
        "suppliers",
        json!({ "item_code": "OLD", "properties": { "name": "Old Co" } }),
    )
    .await;
    create_table(
        &app,
        json!({ "name": "Parts", "id_mode": "user", "fields": [
            { "name": "Name", "data_type": "text" },
            { "name": "Serial", "data_type": "text" },
            { "name": "Weight", "data_type": "number" },
            { "name": "Drawing", "data_type": "text" },
            { "name": "Supplier", "data_type": "record_link",
              "config": { "target_item_type_id": suppliers["id"] } }
        ]}),
    )
    .await;
    (app, old)
}

#[sqlx::test(migrations = "./migrations")]
async fn test_quality_counts_each_kind(pool: PgPool) {
    let (app, _) = quality_fixture(pool).await;
    // P-1 clean; P-2 missing name; P-3 and P-4 share a serial; P-5 out of
    // range; P-6 bad drawing
    let rows = [
        json!({ "item_code": "P-1", "properties": { "name": "a", "serial": "S1", "weight": 1, "drawing": "DWG-0001" } }),
        json!({ "item_code": "P-2", "properties": { "serial": "S2" } }),
        json!({ "item_code": "P-3", "properties": { "name": "c", "serial": "S3" } }),
        json!({ "item_code": "P-4", "properties": { "name": "d", "serial": "S4" } }),
        json!({ "item_code": "P-5", "properties": { "name": "e", "weight": 900 } }),
        json!({ "item_code": "P-6", "properties": { "name": "f", "drawing": "sketch" } }),
    ];
    for r in rows {
        create_record(&app, "parts", r).await;
    }
    // Rules added over existing data, as teams do with imported sheets
    let parts = get(&app, "/api/item-types/parts").await;
    let field = |key: &str| -> String {
        parts["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["key"] == key)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let patch = |key: &str, body: Value| {
        let uri = format!("/api/item-types/parts/fields/{}", field(key));
        let app = app.clone();
        async move {
            let (status, body) = send(&app, Method::PATCH, &uri, None, Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{}", body);
        }
    };
    patch("name", json!({ "is_required": true })).await;
    patch("weight", json!({ "config": { "min": 0, "max": 500 } })).await;
    patch("drawing", json!({ "config": { "pattern": "DWG-\\d{4}" } })).await;
    // Make the serial clash before the unique rule exists
    let p4 = &get(&app, "/api/item-types/parts/items").await[3];
    assert_eq!(p4["item_code"], "P-4");
    let (s, b) = patch_item(&app, p4, json!({ "properties": { "serial": "S9" } })).await;
    assert_eq!(s, StatusCode::OK, "{}", b);
    let p3 = &get(&app, "/api/item-types/parts/items").await[2];
    let (s, b) = patch_item(&app, p3, json!({ "properties": { "serial": "S9" } })).await;
    // unique rule is not on yet, so this is allowed
    assert_eq!(s, StatusCode::OK, "{}", b);
    patch("serial", json!({ "config": { "unique": true } })).await;
    let body = get(&app, "/api/quality").await;
    let parts = table(&body, "parts");
    assert_eq!(parts["record_count"], 6, "{}", parts);
    let counts = &parts["counts"];
    assert_eq!(counts["missing_required"], 1, "{}", parts);
    assert_eq!(counts["duplicate"], 2, "{}", parts);
    assert_eq!(counts["out_of_range"], 1, "{}", parts);
    assert_eq!(counts["pattern_mismatch"], 1, "{}", parts);

    // Drill-down returns the exact records
    let ids = get(&app, "/api/quality/parts/items?kind=duplicate").await;
    assert_eq!(ids.as_array().unwrap().len(), 2, "{}", ids);
    let ids = get(
        &app,
        "/api/quality/parts/items?kind=missing_required&field=name",
    )
    .await;
    assert_eq!(ids.as_array().unwrap().len(), 1, "{}", ids);
    let (status, _) = send(
        &app,
        Method::GET,
        "/api/quality/parts/items?kind=nonsense",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_quality_obsolete_link(pool: PgPool) {
    let (app, old) = quality_fixture(pool).await;
    create_record(
        &app,
        "parts",
        json!({ "item_code": "P-1", "properties": { "name": "a" }, "links": { "supplier": old["id"] } }),
    )
    .await;
    // The released part pins Old A; releasing Old B obsoletes Old A
    let part = &get(&app, "/api/item-types/parts/items").await[0];
    let (s, b) = submit_and_release(&app, id(&old)).await;
    assert_eq!(s, StatusCode::OK, "{}", b);
    let (s, b) = submit_and_release(&app, id(part)).await;
    assert_eq!(s, StatusCode::OK, "{}", b);
    let (s, revised) = send(
        &app,
        Method::POST,
        &format!("/api/items/{}/revise", id(&old)),
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{}", revised);
    let (s, b) = submit_and_release(&app, revised["id"].as_str().unwrap()).await;
    assert_eq!(s, StatusCode::OK, "{}", b);
    let body = get(&app, "/api/quality").await;
    let parts = table(&body, "parts");
    assert_eq!(parts["counts"]["obsolete_link"], 1, "{}", parts);
    assert_eq!(parts["clean_pct"], 0.0, "{}", parts);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_quality_clean_pct(pool: PgPool) {
    let (app, _) = quality_fixture(pool).await;
    create_record(
        &app,
        "parts",
        json!({ "item_code": "P-1", "properties": { "name": "a" } }),
    )
    .await;
    create_record(
        &app,
        "parts",
        json!({ "item_code": "P-2", "properties": { "name": "b" } }),
    )
    .await;
    create_record(
        &app,
        "parts",
        json!({ "item_code": "P-3", "properties": { "name": "c", "serial": "X" } }),
    )
    .await;
    create_record(
        &app,
        "parts",
        json!({ "item_code": "P-4", "properties": {} }),
    )
    .await;
    let parts = get(&app, "/api/item-types/parts").await;
    let name_id = parts["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "name")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (s, b) = send(
        &app,
        Method::PATCH,
        &format!("/api/item-types/parts/fields/{}", name_id),
        None,
        Some(json!({ "is_required": true })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{}", b);

    let body = get(&app, "/api/quality").await;
    let parts = table(&body, "parts");
    assert_eq!(parts["clean_pct"], 75.0, "{}", parts);
    // Suppliers: 1 clean record; overall 4 of 5 records clean
    assert_eq!(body["overall_clean_pct"], 80.0, "{}", body);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_quality_empty_table_is_100(pool: PgPool) {
    let app = build_router(pool);
    create_table(
        &app,
        json!({ "name": "Empty", "id_mode": "user", "fields": [{ "name": "Name", "data_type": "text", "is_required": true }] }),
    )
    .await;
    let body = get(&app, "/api/quality").await;
    assert_eq!(table(&body, "empty")["clean_pct"], 100.0);
    assert_eq!(table(&body, "empty")["record_count"], 0);
    assert_eq!(body["overall_clean_pct"], 100.0);
}
