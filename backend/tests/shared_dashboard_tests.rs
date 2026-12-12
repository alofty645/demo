mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

/// Suppliers (country) and Parts (material, weight, supplier link).
async fn fixture(pool: PgPool) -> axum::Router {
    let app = build_router(pool);
    let suppliers = create_table(
        &app,
        json!({ "name": "Suppliers", "id_mode": "user", "fields": [{ "name": "Country", "data_type": "text" }] }),
    )
    .await;
    let acme = create_record(
        &app,
        "suppliers",
        json!({ "item_code": "ACME", "properties": { "country": "UK" } }),
    )
    .await;
    create_record(
        &app,
        "suppliers",
        json!({ "item_code": "BETA", "properties": { "country": "Italy" } }),
    )
    .await;
    create_table(
        &app,
        json!({ "name": "Parts", "id_mode": "user", "fields": [
            { "name": "Material", "data_type": "text" },
            { "name": "Weight", "data_type": "number" },
            { "name": "Supplier", "data_type": "record_link",
              "config": { "target_item_type_id": suppliers["id"] } }
        ]}),
    )
    .await;
    for (code, material, weight) in [
        ("P-1", "Steel", 10),
        ("P-2", "Steel", 30),
        ("P-3", "Brass", 5),
    ] {
        create_record(
            &app,
            "parts",
            json!({ "item_code": code, "properties": { "material": material, "weight": weight },
                    "links": { "supplier": id(&acme) } }),
        )
        .await;
    }
    app
}

async fn call(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    send(app, method, uri, None, body).await
}

#[sqlx::test(migrations = "./migrations")]
async fn test_shared_dashboard_mixes_tables(pool: PgPool) {
    let app = fixture(pool).await;
    let (status, dash) = call(
        &app,
        Method::POST,
        "/api/dashboards",
        Some(json!({ "name": "HX-200 programme", "description": "Parts and suppliers" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", dash);
    let did = id(&dash).to_string();

    // Same name again (any case) is refused; empty name is refused
    let (status, _) = call(
        &app,
        Method::POST,
        "/api/dashboards",
        Some(json!({ "name": "hx-200 PROGRAMME" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call(
        &app,
        Method::POST,
        "/api/dashboards",
        Some(json!({ "name": "  " })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let charts = format!("/api/dashboards/{}/charts", did);
    let (status, weight) = call(
        &app,
        Method::POST,
        &charts,
        Some(json!({
            "table": "parts", "title": "Weight by material", "kind": "bar",
            "config": { "group_by": "material", "measure": "sum", "value_field": "weight" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", weight);
    let (status, body) = call(&app, Method::POST, &charts, Some(json!({
        "table": "suppliers", "title": "Suppliers", "kind": "kpi", "config": { "measure": "count" }
    }))).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    // Link paths work on a shared chart too
    let (status, body) = call(
        &app,
        Method::POST,
        &charts,
        Some(json!({
            "table": "parts", "title": "Parts by supplier country", "kind": "pie",
            "config": { "group_by": "supplier.country" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    // Unknown table, and a column the table doesn't have
    let (status, _) = call(
        &app,
        Method::POST,
        &charts,
        Some(json!({
            "table": "nope", "title": "x", "kind": "kpi", "config": {}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = call(
        &app,
        Method::POST,
        &charts,
        Some(json!({
            "table": "suppliers", "title": "x", "kind": "bar", "config": { "group_by": "material" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let page = get(&app, &format!("/api/dashboards/{}?tz=Europe/London", did)).await;
    assert_eq!(page["name"], "HX-200 programme");
    assert_eq!(page["chart_count"], 3);
    let tables: Vec<&str> = page["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["slug"].as_str().unwrap())
        .collect();
    assert_eq!(tables, ["parts", "suppliers"]);
    let c = page["charts"].as_array().unwrap();
    assert_eq!(c[0]["type_slug"], "parts");
    let steel = c[0]["data"]["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["key"] == "Steel")
        .unwrap();
    assert_eq!(steel["value"], 40.0);
    assert_eq!(c[1]["type_slug"], "suppliers");
    assert_eq!(c[1]["data"]["value"], 2.0);
    assert_eq!(c[2]["data"]["buckets"][0]["key"], "UK");
    assert_eq!(c[2]["data"]["buckets"][0]["count"], 3);

    // Shared charts don't show on the table's own tab
    let tab = get(&app, "/api/item-types/parts/dashboard").await;
    assert!(tab["charts"]
        .as_array()
        .unwrap()
        .iter()
        .all(|ch| ch["title"] != "Weight by material"));

    // Edit keeps the table; reorder; delete
    let chart_uri = format!("/api/dashboards/{}/charts/{}", did, id(&weight));
    let (status, body) = call(
        &app,
        Method::PATCH,
        &chart_uri,
        Some(json!({
            "title": "Average weight", "kind": "bar",
            "config": { "group_by": "material", "measure": "avg", "value_field": "weight" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    let ids: Vec<Value> = c.iter().map(|ch| ch["id"].clone()).rev().collect();
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/api/dashboards/{}/order", did),
        Some(json!({ "chart_ids": ids })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let page = get(&app, &format!("/api/dashboards/{}", did)).await;
    assert_eq!(page["charts"][2]["title"], "Average weight");
    assert_eq!(page["charts"][2]["data"]["buckets"][0]["value"], 20.0);
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/api/dashboards/{}/order", did),
        Some(json!({ "chart_ids": [ids[0]] })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // A per-table chart id can't be edited through the shared dashboard
    let (_, own) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/dashboard/charts",
        None,
        Some(json!({ "title": "Own", "kind": "kpi", "config": {} })),
    )
    .await;
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/api/dashboards/{}/charts/{}", did, id(&own)),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(&app, Method::DELETE, &chart_uri, None).await;
    assert_eq!(status, StatusCode::OK);

    // Rename, clear description, list, delete
    let (status, body) = call(
        &app,
        Method::PATCH,
        &format!("/api/dashboards/{}", did),
        Some(json!({ "name": "Programme", "description": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["description"], Value::Null);
    let list = get(&app, "/api/dashboards").await;
    assert_eq!(list[0]["name"], "Programme");
    assert_eq!(list[0]["chart_count"], 2);
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/api/dashboards/{}", did),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&app, Method::GET, &format!("/api/dashboards/{}", did), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The table's own chart is untouched
    let tab = get(&app, "/api/item-types/parts/dashboard").await;
    assert!(tab["charts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|ch| ch["title"] == "Own"));
}
