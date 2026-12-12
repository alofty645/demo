mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

/// Parts with a weight in kg and a cost; Assemblies linking several parts.
async fn fixture(pool: PgPool) -> (axum::Router, Value) {
    let app = build_router(pool);
    let parts = create_table(
        &app,
        json!({ "name": "Parts", "id_mode": "user", "fields": [
            { "name": "Weight", "data_type": "unit_number", "config": { "unit": "kg" } },
            { "name": "Cost", "data_type": "number" },
            { "name": "Notes", "data_type": "text" }
        ]}),
    )
    .await;
    let mut ids = vec![];
    for (code, w, c, n) in [
        ("P-1", json!(1.5), json!(10), json!("a")),
        ("P-2", json!(2.25), json!(30), json!(null)),
        ("P-3", json!(null), json!(5), json!("c")),
    ] {
        let item = create_record(
            &app,
            "parts",
            json!({ "item_code": code, "properties": { "weight": w, "cost": c, "notes": n } }),
        )
        .await;
        ids.push(id(&item).to_string());
    }
    create_table(
        &app,
        json!({ "name": "Assemblies", "id_mode": "user", "fields": [
            { "name": "Parts", "data_type": "record_link",
              "config": { "target_item_type_id": parts["id"], "allow_multiple": true } }
        ]}),
    )
    .await;
    let asm = create_record(
        &app,
        "assemblies",
        json!({ "item_code": "A-1", "links": { "parts": ids } }),
    )
    .await;
    (app, asm)
}

async fn add_field(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        "/api/item-types/assemblies/fields",
        None,
        Some(body),
    )
    .await
}

fn rollup(name: &str, target: &str, aggregate: &str) -> Value {
    json!({ "name": name, "data_type": "lookup",
            "config": { "link_field_key": "parts", "target_field_key": target, "aggregate": aggregate } })
}

#[sqlx::test]
async fn rollups_summarise_linked_records(pool: PgPool) {
    let (app, asm) = fixture(pool).await;
    for (name, target, agg) in [
        ("Total weight", "weight", "sum"),
        ("Total cost", "cost", "sum"),
        ("Average cost", "cost", "avg"),
        ("Cheapest", "cost", "min"),
        ("Dearest", "cost", "max"),
        ("Parts with notes", "notes", "count"),
    ] {
        let (status, body) = add_field(&app, rollup(name, target, agg)).await;
        assert_eq!(status, StatusCode::OK, "{}", body);
    }
    // A plain lookup still lists the values
    let (status, _) = add_field(
        &app,
        json!({ "name": "All costs", "data_type": "lookup",
                "config": { "link_field_key": "parts", "target_field_key": "cost" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let item = get_item(&app, id(&asm)).await;
    let l = &item["lookups"];
    assert_eq!(l["total_weight"], json!({ "value": 3.75, "unit": "kg" }));
    assert_eq!(l["total_cost"], json!(45.0));
    assert_eq!(l["average_cost"], json!(15.0));
    assert_eq!(l["cheapest"], json!(5.0));
    assert_eq!(l["dearest"], json!(30.0));
    assert_eq!(l["parts_with_notes"], json!(2));
    assert_eq!(l["all_costs"], json!("10, 30, 5"));
}

#[sqlx::test]
async fn rollups_reject_bad_config(pool: PgPool) {
    let (app, _) = fixture(pool).await;
    let (status, body) = add_field(&app, rollup("Sum notes", "notes", "sum")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    let (status, _) = add_field(&app, rollup("Median", "cost", "median")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

const RULES: &str = "/api/item-types/parts/format-rules";

#[sqlx::test]
async fn format_rules_round_trip_and_validate(pool: PgPool) {
    let (app, _) = fixture(pool).await;
    let (_, empty) = send(&app, Method::GET, RULES, None, None).await;
    assert_eq!(empty["rules"], json!([]));

    let rules = json!({ "rules": [
        { "field_key": "cost", "operator": "gt", "value": "20", "color": "red" },
        { "field_key": "weight", "operator": "lt", "compare_to": "cost", "color": "amber", "apply_to": "row" },
        { "field_key": "notes", "operator": "blank", "color": "grey" },
        { "field_key": "notes", "operator": "contains", "value": "urgent", "color": "purple" }
    ]});
    let (status, saved) = send(&app, Method::PUT, RULES, Some(PRIYA), Some(rules)).await;
    assert_eq!(status, StatusCode::OK, "{}", saved);
    assert_eq!(saved["rules"][0]["value"], json!(20.0));
    assert_eq!(saved["rules"][0]["apply_to"], "cell");
    assert_eq!(saved["rules"][1]["compare_to"], "cost");

    let (_, read) = send(&app, Method::GET, RULES, Some(SAM), None).await;
    assert_eq!(read["rules"].as_array().unwrap().len(), 4);

    // Each bad rule is reported by its position
    let (status, body) = send(
        &app,
        Method::PUT,
        RULES,
        None,
        Some(json!({ "rules": [
            { "field_key": "notes", "operator": "gt", "value": 3, "color": "red" },
            { "field_key": "cost", "operator": "gt", "value": "lots", "color": "red" },
            { "field_key": "cost", "operator": "gt", "value": 3, "color": "pink" },
            { "field_key": "nope", "operator": "blank", "color": "red" },
            { "field_key": "cost", "operator": "gt", "compare_to": "notes", "color": "red" }
        ]})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let details = body["error"]["details"].as_object().unwrap();
    assert_eq!(details.len(), 5, "{}", body);

    // Nothing changed
    let (_, read) = send(&app, Method::GET, RULES, None, None).await;
    assert_eq!(read["rules"].as_array().unwrap().len(), 4);

    // Clearing works
    let (status, _) = send(&app, Method::PUT, RULES, None, Some(json!({ "rules": [] }))).await;
    assert_eq!(status, StatusCode::OK);
}
