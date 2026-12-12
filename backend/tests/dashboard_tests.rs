mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

/// Suppliers ACME and BETA; Parts with a material choice, a weight and a
/// multi-record supplier link. Four parts, one of them released.
async fn fixture(pool: PgPool) -> axum::Router {
    let app = build_router(pool);
    let suppliers = create_table(
        &app,
        json!({ "name": "Suppliers", "id_mode": "user", "fields": [{ "name": "Name", "data_type": "text" }] }),
    )
    .await;
    let acme = create_record(
        &app,
        "suppliers",
        json!({ "item_code": "ACME", "properties": { "name": "Acme" } }),
    )
    .await;
    let beta = create_record(
        &app,
        "suppliers",
        json!({ "item_code": "BETA", "properties": { "name": "Beta" } }),
    )
    .await;
    create_table(
        &app,
        json!({ "name": "Parts", "id_mode": "user", "fields": [
            { "name": "Material", "data_type": "enum", "config": { "options": ["Steel", "Aluminium", "Brass"] } },
            { "name": "Weight", "data_type": "number" },
            { "name": "Supplier", "data_type": "record_link",
              "config": { "target_item_type_id": suppliers["id"], "allow_multiple": true } }
        ]}),
    )
    .await;
    let rows = [
        (
            "P-1",
            json!({ "material": "Steel", "weight": 10 }),
            json!([id(&acme)]),
        ),
        (
            "P-2",
            json!({ "material": "Steel", "weight": 30 }),
            json!([id(&acme), id(&beta)]),
        ),
        (
            "P-3",
            json!({ "material": "Brass", "weight": 5 }),
            json!([]),
        ),
        ("P-4", json!({}), json!([id(&beta)])),
    ];
    for (i, (code, props, links)) in rows.into_iter().enumerate() {
        let item = create_record(
            &app,
            "parts",
            json!({ "item_code": code, "properties": props, "links": { "supplier": links } }),
        )
        .await;
        if i == 0 {
            let (status, body) = submit_and_release(&app, id(&item)).await;
            assert_eq!(status, StatusCode::OK, "{}", body);
        }
    }
    app
}

async fn add_chart(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        "/api/item-types/parts/dashboard/charts",
        None,
        Some(body),
    )
    .await
}

fn chart<'a>(dashboard: &'a Value, title: &str) -> &'a Value {
    dashboard["charts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["title"] == title)
        .unwrap_or_else(|| panic!("no chart {}", title))
}

/// (label, value) pairs of a bar/pie chart, in order.
fn buckets(chart: &Value) -> Vec<(String, f64)> {
    chart["data"]["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            (
                b["label"].as_str().unwrap().to_string(),
                b["value"].as_f64().unwrap(),
            )
        })
        .collect()
}

fn pairs(v: &[(&str, f64)]) -> Vec<(String, f64)> {
    v.iter().map(|(l, n)| (l.to_string(), *n)).collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn test_count_sum_and_avg_by_field(pool: PgPool) {
    let app = fixture(pool).await;
    for body in [
        json!({ "title": "By material", "kind": "bar", "config": { "group_by": "material" } }),
        json!({ "title": "Weight by material", "kind": "bar",
                "config": { "group_by": "material", "measure": "sum", "value_field": "weight" } }),
        json!({ "title": "Avg weight by supplier", "kind": "bar",
                "config": { "group_by": "supplier", "measure": "avg", "value_field": "weight" } }),
        json!({ "title": "By supplier", "kind": "bar", "config": { "group_by": "supplier" } }),
        json!({ "title": "By state", "kind": "pie", "config": { "group_by": "lifecycle_state" } }),
    ] {
        let (status, body) = add_chart(&app, body).await;
        assert_eq!(status, StatusCode::OK, "{}", body);
    }
    let dash = get(&app, "/api/item-types/parts/dashboard?tz=Europe/London").await;

    assert_eq!(dash["summary"]["records"], 4);
    assert_eq!(dash["summary"]["released"], 1);
    assert_eq!(dash["summary"]["draft"], 3);

    // Enum buckets follow the option order; blanks last; options nobody uses are left out
    assert_eq!(
        buckets(chart(&dash, "By material")),
        pairs(&[("Steel", 2.0), ("Brass", 1.0), ("(blank)", 1.0)])
    );
    assert_eq!(
        buckets(chart(&dash, "Weight by material")),
        pairs(&[("Steel", 40.0), ("Brass", 5.0), ("(blank)", 0.0)])
    );
    // A part linked to two suppliers counts under each; no link = blank
    assert_eq!(
        buckets(chart(&dash, "By supplier")),
        pairs(&[("ACME", 2.0), ("BETA", 2.0), ("(blank)", 1.0)])
    );
    // Average skips records without a weight (P-4); largest first
    assert_eq!(
        buckets(chart(&dash, "Avg weight by supplier")),
        pairs(&[("BETA", 30.0), ("ACME", 20.0), ("(blank)", 5.0)])
    );
    assert_eq!(
        buckets(chart(&dash, "By state")),
        pairs(&[("Draft", 3.0), ("Released", 1.0)])
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_progress_counts_from_audit_log(pool: PgPool) {
    let app = fixture(pool).await;
    let (status, body) = add_chart(
        &app,
        json!({ "title": "Progress", "kind": "line",
                "config": { "series": ["released", "created"], "cumulative": true } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    // Lines keep a fixed order whatever order they were picked in
    assert_eq!(body["config"]["series"], json!(["created", "released"]));

    let dash = get(&app, "/api/item-types/parts/dashboard").await;
    let data = &chart(&dash, "Progress")["data"];
    assert_eq!(data["dates"].as_array().unwrap().len(), 1, "{}", data);
    assert_eq!(data["series"][0]["key"], "created");
    assert_eq!(data["series"][0]["values"], json!([4]));
    assert_eq!(data["series"][1]["values"], json!([1]));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_chart_validation(pool: PgPool) {
    let app = fixture(pool).await;
    let cases = [
        (
            json!({ "title": " ", "kind": "bar", "config": { "group_by": "material" } }),
            "title",
        ),
        (
            json!({ "title": "x", "kind": "radar", "config": {} }),
            "kind",
        ),
        (
            json!({ "title": "x", "kind": "bar", "config": { "group_by": "nope" } }),
            "group_by",
        ),
        // Numbers are measured, not grouped
        (
            json!({ "title": "x", "kind": "bar", "config": { "group_by": "weight" } }),
            "group_by",
        ),
        (
            json!({ "title": "x", "kind": "bar",
                 "config": { "group_by": "material", "measure": "sum", "value_field": "material" } }),
            "value_field",
        ),
        (
            json!({ "title": "x", "kind": "line", "config": { "series": [] } }),
            "series",
        ),
        (
            json!({ "title": "x", "kind": "line", "config": { "series": ["deleted"] } }),
            "series",
        ),
    ];
    for (body, key) in cases {
        let (status, err) = add_chart(&app, body.clone()).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{} -> {}",
            body,
            err
        );
        assert!(
            err["error"]["details"][key].is_string(),
            "{} -> {}",
            body,
            err
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn test_edit_reorder_delete(pool: PgPool) {
    let app = fixture(pool).await;
    let (_, a) = add_chart(
        &app,
        json!({ "title": "A", "kind": "bar", "config": { "group_by": "material" } }),
    )
    .await;
    let (_, b) = add_chart(
        &app,
        json!({ "title": "B", "kind": "line", "config": { "series": ["created"] } }),
    )
    .await;
    let base = "/api/item-types/parts/dashboard";

    // Edit: switch A to a pie of suppliers
    let (status, edited) = send(
        &app,
        Method::PATCH,
        &format!("{}/charts/{}", base, id(&a)),
        None,
        Some(json!({ "title": "A2", "kind": "pie", "config": { "group_by": "supplier" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", edited);
    assert_eq!(edited["kind"], "pie");

    // Reorder: B first; an incomplete list is refused
    let (status, _) = send(
        &app,
        Method::PUT,
        &format!("{}/order", base),
        None,
        Some(json!({ "chart_ids": [id(&b)] })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = send(
        &app,
        Method::PUT,
        &format!("{}/order", base),
        None,
        Some(json!({ "chart_ids": [id(&b), id(&a)] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let dash = get(&app, base).await;
    let titles: Vec<&str> = dash["charts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["B", "A2"]);

    // Delete
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("{}/charts/{}", base, id(&b)),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("{}/charts/{}", base, id(&b)),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let dash = get(&app, base).await;
    assert_eq!(dash["charts"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_removed_column_reports_problem(pool: PgPool) {
    let app = fixture(pool.clone()).await;
    // Material is set on records, so drop it under the API's feet the way a
    // later column delete would, and check the chart reports it.
    let (_, _) = add_chart(
        &app,
        json!({ "title": "M", "kind": "bar", "config": { "group_by": "material" } }),
    )
    .await;
    sqlx::query("DELETE FROM field_definitions WHERE key = 'material'")
        .execute(&pool)
        .await
        .unwrap();
    let dash = get(&app, "/api/item-types/parts/dashboard").await;
    assert!(chart(&dash, "M")["data"]["problem"].is_string(), "{}", dash);

    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM outbox_events WHERE event_type LIKE 'DASHBOARD_%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(events, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_records_behind_a_bucket(pool: PgPool) {
    let app = fixture(pool).await;
    let codes = |ids: Value| {
        let app = app.clone();
        async move {
            let mut codes: Vec<String> = Vec::new();
            for id in ids.as_array().unwrap() {
                let item = get_item(&app, id.as_str().unwrap()).await;
                codes.push(item["item_code"].as_str().unwrap().to_string());
            }
            codes.sort();
            codes
        }
    };
    let base = "/api/item-types/parts/dashboard/records";
    let steel = get(&app, &format!("{}?group_by=material&key=Steel", base)).await;
    assert_eq!(codes(steel).await, ["P-1", "P-2"]);
    // No key = the blank bucket
    let blank = get(&app, &format!("{}?group_by=material", base)).await;
    assert_eq!(codes(blank).await, ["P-4"]);
    // A multi-link record is in each of its targets' buckets
    let acme = get(&app, &format!("{}?group_by=supplier&key=ACME", base)).await;
    assert_eq!(codes(acme).await, ["P-1", "P-2"]);
    let no_supplier = get(&app, &format!("{}?group_by=supplier", base)).await;
    assert_eq!(codes(no_supplier).await, ["P-3"]);
    let released = get(
        &app,
        &format!("{}?group_by=lifecycle_state&key=Released", base),
    )
    .await;
    assert_eq!(codes(released).await, ["P-1"]);

    let (status, _) = send(
        &app,
        Method::GET,
        &format!("{}?group_by=nope&key=x", base),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
