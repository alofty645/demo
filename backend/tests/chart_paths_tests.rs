//! Charts across linked tables (link paths and lookups), calculated
//! columns, and chart previews (used for drill-down).
mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

/// Suppliers (country) ← Parts (qty, unit cost, total = qty * cost, suppliers)
/// ← Tests (part, result). Part P-2 has two UK suppliers.
async fn fixture(pool: PgPool) -> axum::Router {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let app = build_router(pool);
    let suppliers = create_table(
        &app,
        json!({ "name": "Suppliers", "id_mode": "user", "fields": [
            { "name": "Country", "data_type": "enum", "config": { "options": ["UK", "DE", "US"] } }
        ]}),
    )
    .await;
    let mut s = Vec::new();
    for (code, country) in [("S-1", "UK"), ("S-2", "UK"), ("S-3", "DE")] {
        s.push(
            create_record(
                &app,
                "suppliers",
                json!({ "item_code": code, "properties": { "country": country } }),
            )
            .await,
        );
    }
    let parts = create_table(
        &app,
        json!({ "name": "Parts", "id_mode": "user", "fields": [
            { "name": "Qty", "data_type": "number" },
            { "name": "Unit cost", "data_type": "unit_number", "config": { "unit": "GBP" } },
            { "name": "Suppliers", "data_type": "record_link",
              "config": { "target_item_type_id": suppliers["id"], "allow_multiple": true } }
        ]}),
    )
    .await;
    let (status, body) = add_field(
        &app,
        "parts",
        json!({ "name": "Total cost", "data_type": "formula",
                "config": { "expression": "[Qty] * [Unit cost]", "unit": "GBP" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut p = Vec::new();
    for (code, qty, cost, sup) in [
        ("P-1", json!(2), json!(10), vec![id(&s[0])]),
        ("P-2", json!(3), json!(5), vec![id(&s[0]), id(&s[1])]),
        ("P-3", json!(1), Value::Null, vec![id(&s[2])]),
    ] {
        p.push(
            create_record(
                &app,
                "parts",
                json!({ "item_code": code, "properties": { "qty": qty, "unit_cost": cost }, "links": { "suppliers": sup } }),
            )
            .await,
        );
    }
    create_table(
        &app,
        json!({ "name": "Tests", "id_mode": "user", "fields": [
            { "name": "Result", "data_type": "enum", "config": { "options": ["Pass", "Fail"] } },
            { "name": "Part", "data_type": "record_link", "config": { "target_item_type_id": parts["id"] } }
        ]}),
    )
    .await;
    let (status, body) = add_field(
        &app,
        "tests",
        json!({ "name": "Part cost", "data_type": "lookup",
                "config": { "link_field_key": "part", "target_field_key": "total_cost" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for (code, result, part) in [
        ("T-1", "Pass", &p[0]),
        ("T-2", "Fail", &p[1]),
        ("T-3", "Fail", &p[1]),
        ("T-4", "Pass", &p[2]),
    ] {
        create_record(
            &app,
            "tests",
            json!({ "item_code": code, "properties": { "result": result }, "links": { "part": id(part) } }),
        )
        .await;
    }
    app
}

async fn add_field(app: &axum::Router, slug: &str, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        &format!("/api/item-types/{slug}/fields"),
        None,
        Some(body),
    )
    .await
}

async fn preview(app: &axum::Router, slug: &str, kind: &str, config: Value) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        &format!("/api/item-types/{slug}/dashboard/preview"),
        None,
        Some(json!({ "kind": kind, "config": config })),
    )
    .await
}

fn pairs(data: &Value) -> Vec<(String, Value)> {
    data["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["label"].as_str().unwrap().to_string(), b["value"].clone()))
        .collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn test_calculated_column_values(pool: PgPool) {
    let app = fixture(pool).await;
    let parts = get(&app, "/api/item-types/parts/items").await;
    let total = |code: &str| {
        parts
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["item_code"] == code)
            .unwrap()["lookups"]["total_cost"]
            .clone()
    };
    assert_eq!(total("P-1"), json!({ "value": 20.0, "unit": "GBP" }));
    assert_eq!(total("P-2"), json!({ "value": 15.0, "unit": "GBP" }));
    // No unit cost: blank, not zero
    assert_eq!(total("P-3"), Value::Null);

    // The expression is saved with column keys
    let t = get(&app, "/api/item-types/parts").await;
    let f = t["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "total_cost")
        .unwrap()
        .clone();
    assert_eq!(f["config"]["expression"], "qty * unit_cost");
    assert_eq!(f["config"]["refs"], json!(["qty", "unit_cost"]));

    // Can't be set, can't be required, and its inputs can't be deleted
    let p1 = parts
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["item_code"] == "P-1")
        .unwrap()
        .clone();
    let (status, _) = patch_item(
        &app,
        &p1,
        json!({ "properties": { "total_cost": 5 }, "expected_updated_at": p1["updated_at"] }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let qty_id = t["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "qty")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Clear qty values first so only the formula holds the column
    for item in parts.as_array().unwrap() {
        let current = get_item(&app, item["id"].as_str().unwrap()).await;
        let (status, body) = patch_item(
            &app,
            &current,
            json!({ "properties": { "qty": null }, "expected_updated_at": current["updated_at"] }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, body) = send(
        &app,
        Method::DELETE,
        &format!("/api/item-types/parts/fields/{qty_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Total cost"));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_formula_validation(pool: PgPool) {
    let app = fixture(pool).await;
    for (expr, want) in [
        ("[Qty] * [Nope]", "No column called"),
        ("[Suppliers] + 1", "isn't a number or date"),
        ("qty *", "ends too soon"),
    ] {
        let (status, body) = add_field(
            &app,
            "parts",
            json!({ "name": "Bad", "data_type": "formula", "config": { "expression": expr } }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{expr}: {body}");
        let msg = body["error"]["details"]["expression"]
            .as_str()
            .unwrap_or_default();
        assert!(msg.contains(want), "{expr}: {body}");
    }
    let (status, _) = add_field(
        &app,
        "parts",
        json!({ "name": "Req", "data_type": "formula", "is_required": true, "config": { "expression": "qty" } }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_charts_follow_links(pool: PgPool) {
    let app = fixture(pool).await;
    // Tests by their part's suppliers' country: two hops
    let (status, body) = preview(
        &app,
        "tests",
        "bar",
        json!({ "group_by": "part.suppliers.country" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["group"]["name"], "Part › Suppliers › Country");
    // T-2 and T-3 use P-2, which has two UK suppliers: each test counts once under UK
    assert_eq!(
        pairs(&body["data"]),
        vec![
            ("UK".to_string(), json!(3.0)),
            ("DE".to_string(), json!(1.0))
        ]
    );

    // Sum a calculated column through a link
    let (status, body) = preview(
        &app,
        "tests",
        "bar",
        json!({ "group_by": "result", "measure": "sum", "value_field": "part.total_cost" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        pairs(&body["data"]),
        vec![
            ("Pass".to_string(), json!(20.0)),
            ("Fail".to_string(), json!(30.0))
        ]
    );
    assert_eq!(body["data"]["unit"], "GBP");

    // Filters can use paths too
    let (status, body) = preview(
        &app,
        "tests",
        "kpi",
        json!({ "filters": [{ "column": "part.suppliers.country", "values": ["DE"] }] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["value"], 1.0);

    // Records behind a bar
    let ids = get(
        &app,
        "/api/item-types/tests/dashboard/records?group_by=part.suppliers.country&key=UK",
    )
    .await;
    assert_eq!(ids.as_array().unwrap().len(), 3);

    // A lookup column groups like the path it stands for
    let t = get(&app, "/api/item-types/tests").await;
    let lookup = t["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["data_type"] == "lookup")
        .unwrap()["key"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = preview(
        &app,
        "tests",
        "kpi",
        json!({ "measure": "max", "value_field": lookup }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["value"], 20.0, "{body}");
    // and the grid shows the looked-up calculated value
    let tests = get(&app, "/api/item-types/tests/items").await;
    let t1 = tests
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["item_code"] == "T-1")
        .unwrap();
    assert_eq!(
        t1["lookups"][&lookup],
        json!({ "value": 20.0, "unit": "GBP" })
    );

    // Bad paths
    for key in ["part.nope", "result.country", "part.suppliers.country.x"] {
        let (status, body) = preview(&app, "tests", "bar", json!({ "group_by": key })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{key}: {body}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn test_preview_is_a_drill_down(pool: PgPool) {
    let app = fixture(pool).await;
    // Drill from "Fail" into parts: the same chart, filtered to the bar, grouped by the next column
    let (status, body) = preview(
        &app,
        "tests",
        "bar",
        json!({ "group_by": "part", "filters": [{ "column": "result", "values": ["Fail"] }] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(pairs(&body["data"]), vec![("P-2".to_string(), json!(2.0))]);
    // Normalized config comes back
    assert_eq!(body["config"]["measure"], "count");
    let (status, _) = preview(&app, "tests", "bar", json!({ "group_by": "nope" })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
