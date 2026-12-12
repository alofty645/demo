//! Date columns and the richer dashboard charts: date steps, stacked splits,
//! pivot tables, trends, scatter, KPI tiles, chart and dashboard filters.
mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

/// Tests with a result, a duration, a run date and a part link. Six tests
/// over January to April 2027 (none in February).
async fn fixture(pool: PgPool) -> axum::Router {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let app = build_router(pool);
    let parts = create_table(
        &app,
        json!({ "name": "Parts", "id_mode": "user", "fields": [{ "name": "Name", "data_type": "text" }] }),
    )
    .await;
    let pump = create_record(
        &app,
        "parts",
        json!({ "item_code": "PUMP", "properties": { "name": "Pump" } }),
    )
    .await;
    let valve = create_record(
        &app,
        "parts",
        json!({ "item_code": "VALVE", "properties": { "name": "Valve" } }),
    )
    .await;
    create_table(
        &app,
        json!({ "name": "Tests", "id_mode": "user", "fields": [
            { "name": "Title", "data_type": "text" },
            { "name": "Result", "data_type": "enum", "config": { "options": ["Pass", "Fail"] } },
            { "name": "Hours", "data_type": "number" },
            { "name": "Run on", "data_type": "date" },
            { "name": "Part", "data_type": "record_link", "config": { "target_item_type_id": parts["id"] } }
        ]}),
    )
    .await;
    let rows = [
        ("T-1", "Pass", 2, "2027-01-05", &pump),
        ("T-2", "Fail", 4, "2027-01-20", &pump),
        ("T-3", "Pass", 6, "2027-03-02", &valve),
        ("T-4", "Pass", 8, "2027-04-11", &valve),
        ("T-5", "Fail", 10, "2027-04-12", &pump),
    ];
    for (code, result, hours, date, part) in rows {
        create_record(
            &app,
            "tests",
            json!({ "item_code": code, "properties": { "title": format!("Test {code}"), "result": result, "hours": hours, "run_on": date },
                    "links": { "part": id(part) } }),
        )
        .await;
    }
    // One test not run yet: no date, no result
    create_record(
        &app,
        "tests",
        json!({ "item_code": "T-6", "properties": { "hours": 1 } }),
    )
    .await;
    app
}

async fn add(app: &axum::Router, title: &str, kind: &str, config: Value) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        "/api/item-types/tests/dashboard/charts",
        None,
        Some(json!({ "title": title, "kind": kind, "config": config })),
    )
    .await
}

async fn add_ok(app: &axum::Router, title: &str, kind: &str, config: Value) -> Value {
    let (status, body) = add(app, title, kind, config).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    body
}

async fn dashboard(app: &axum::Router, filters: Option<Value>) -> Value {
    let mut uri = "/api/item-types/tests/dashboard".to_string();
    if let Some(f) = filters {
        uri.push_str(&format!("?filters={}", urlencoding(&f.to_string())));
    }
    let (status, body) = send(app, Method::GET, &uri, None, None).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    body
}

fn urlencoding(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{:02X}", b),
        })
        .collect()
}

fn data<'a>(dash: &'a Value, title: &str) -> &'a Value {
    &dash["charts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["title"] == title)
        .unwrap_or_else(|| panic!("no chart {title}"))["data"]
}

fn labels_values(data: &Value) -> Vec<(String, Value)> {
    data["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["label"].as_str().unwrap().to_string(), b["value"].clone()))
        .collect()
}

fn lv(v: &[(&str, Value)]) -> Vec<(String, Value)> {
    v.iter().map(|(l, n)| (l.to_string(), n.clone())).collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn test_date_column_values(pool: PgPool) {
    let app = fixture(pool).await;
    let item = create_record(
        &app,
        "tests",
        json!({ "item_code": "T-9", "properties": { "run_on": "9/2/2027" } }),
    )
    .await;
    // Day-first spellings are stored as ISO dates
    assert_eq!(item["properties"]["run_on"], "2027-02-09");
    let (status, body) = send(
        &app,
        Method::POST,
        "/api/item-types/tests/items",
        None,
        Some(json!({ "item_code": "T-10", "properties": { "run_on": "someday" } })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["details"]["run_on"],
        "Must be a date (YYYY-MM-DD)"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_group_by_date_steps_fill_gaps(pool: PgPool) {
    let app = fixture(pool).await;
    add_ok(
        &app,
        "By month",
        "bar",
        json!({ "group_by": "run_on", "step": "month" }),
    )
    .await;
    add_ok(&app, "By quarter", "bar", json!({ "group_by": "run_on", "step": "quarter", "measure": "sum", "value_field": "hours" })).await;
    let dash = dashboard(&app, None).await;
    // February has no tests but keeps its place; the undated test is blank, last
    assert_eq!(
        labels_values(data(&dash, "By month")),
        lv(&[
            ("Jan 2027", json!(2.0)),
            ("Feb 2027", json!(0.0)),
            ("Mar 2027", json!(1.0)),
            ("Apr 2027", json!(2.0)),
            ("(blank)", json!(1.0)),
        ])
    );
    assert_eq!(data(&dash, "By month")["group"]["step"], "month");
    assert_eq!(
        labels_values(data(&dash, "By quarter")),
        lv(&[
            ("Q1 2027", json!(12.0)),
            ("Q2 2027", json!(18.0)),
            ("(blank)", json!(1.0))
        ])
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_split_stacks_and_pivot(pool: PgPool) {
    let app = fixture(pool).await;
    add_ok(
        &app,
        "Results by part",
        "bar",
        json!({ "group_by": "part", "split_by": "result" }),
    )
    .await;
    add_ok(&app, "Hours pivot", "table", json!({ "group_by": "part", "split_by": "result", "measure": "avg", "value_field": "hours" })).await;
    let dash = dashboard(&app, None).await;
    let d = data(&dash, "Results by part");
    assert_eq!(
        d["series"],
        json!([{ "key": "Pass", "label": "Pass" }, { "key": "Fail", "label": "Fail" }, { "key": null, "label": "(blank)" }])
    );
    // PUMP: T-1 pass, T-2 fail, T-5 fail
    let pump = &d["buckets"][0];
    assert_eq!(pump["label"], "PUMP");
    assert_eq!(pump["count"], 3);
    let counts: Vec<u64> = pump["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["count"].as_u64().unwrap())
        .collect();
    assert_eq!(counts, [1, 2, 0]);

    let d = data(&dash, "Hours pivot");
    // Largest average first: VALVE (7) before PUMP
    assert_eq!(d["buckets"][0]["label"], "VALVE");
    let pump = &d["buckets"][1];
    assert_eq!(pump["value"], 5.33); // (2 + 4 + 10) / 3
    assert_eq!(pump["parts"][0]["value"], 2.0);
    assert_eq!(pump["parts"][1]["value"], 7.0);
    assert_eq!(pump["parts"][2]["value"], Value::Null);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_trend_scatter_and_kpi(pool: PgPool) {
    let app = fixture(pool).await;
    add_ok(
        &app,
        "Tests run",
        "trend",
        json!({ "group_by": "run_on", "step": "month", "split_by": "result", "cumulative": true }),
    )
    .await;
    add_ok(
        &app,
        "Hours vs date",
        "scatter",
        json!({ "x_field": "run_on", "y_field": "hours", "color_by": "result" }),
    )
    .await;
    add_ok(
        &app,
        "Total hours",
        "kpi",
        json!({ "measure": "sum", "value_field": "hours" }),
    )
    .await;
    let dash = dashboard(&app, None).await;

    let trend = data(&dash, "Tests run");
    assert_eq!(trend["buckets"].as_array().unwrap().len(), 5);
    let scatter = data(&dash, "Hours vs date");
    // T-6 has no date so isn't plotted
    assert_eq!(scatter["plotted"], 5);
    assert_eq!(scatter["points"][0]["x"], "2027-01-05");
    assert_eq!(scatter["points"][0]["y"], 2.0);
    assert_eq!(scatter["points"][0]["group"], "Pass");
    assert_eq!(scatter["points"][0]["label"], "Test T-1");
    assert_eq!(scatter["x"]["kind"], "date");
    let kpi = data(&dash, "Total hours");
    assert_eq!(kpi["value"], 31.0);
    assert_eq!(kpi["records"], 6);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_chart_and_dashboard_filters(pool: PgPool) {
    let app = fixture(pool).await;
    add_ok(
        &app,
        "Failures by part",
        "bar",
        json!({
            "group_by": "part",
            "filters": [{ "column": "result", "values": ["Fail"] }]
        }),
    )
    .await;
    add_ok(&app, "Count", "kpi", json!({})).await;
    add_ok(&app, "Progress", "line", json!({ "series": ["created"] })).await;

    let dash = dashboard(&app, None).await;
    assert_eq!(
        labels_values(data(&dash, "Failures by part")),
        lv(&[("PUMP", json!(2.0))])
    );
    assert_eq!(data(&dash, "Count")["value"], 6.0);

    // Dashboard filters apply to every chart and the summary, on top of a chart's own
    let filters = json!([
        { "column": "run_on", "min": "2027-03-01" },
        { "column": "hours", "max": 9 }
    ]);
    let dash = dashboard(&app, Some(filters)).await;
    assert_eq!(dash["summary"]["records"], 2); // T-3, T-4
    assert_eq!(data(&dash, "Count")["value"], 2.0);
    assert_eq!(labels_values(data(&dash, "Failures by part")), lv(&[]));
    let created: i64 = data(&dash, "Progress")["series"][0]["values"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_i64()
        .unwrap();
    assert_eq!(created, 2);

    // A date bucket as a filter value, and blanks
    let dash = dashboard(
        &app,
        Some(json!([{ "column": "run_on", "step": "month", "values": ["2027-01-01", null] }])),
    )
    .await;
    assert_eq!(dash["summary"]["records"], 3); // T-1, T-2, T-6

    let (status, body) = send(&app, Method::GET, "/api/item-types/tests/dashboard?filters=%5B%7B%22column%22%3A%22nope%22%2C%22values%22%3A%5B%5D%7D%5D", None, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_records_behind_a_part(pool: PgPool) {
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
    let base = "/api/item-types/tests/dashboard/records";
    let fails = get(
        &app,
        &format!("{base}?group_by=part&key=PUMP&split_by=result&split_key=Fail"),
    )
    .await;
    assert_eq!(codes(fails).await, ["T-2", "T-5"]);
    let jan = get(
        &app,
        &format!("{base}?group_by=run_on&step=month&key=2027-01-01"),
    )
    .await;
    assert_eq!(codes(jan).await, ["T-1", "T-2"]);
    let filters = urlencoding(&json!([{ "column": "hours", "min": 5 }]).to_string());
    let filtered = get(
        &app,
        &format!("{base}?group_by=part&key=PUMP&filters={filters}"),
    )
    .await;
    assert_eq!(codes(filtered).await, ["T-5"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_new_chart_validation(pool: PgPool) {
    let app = fixture(pool).await;
    let cases = [
        ("trend", json!({ "group_by": "result" }), "group_by"),
        (
            "trend",
            json!({ "group_by": "run_on", "measure": "avg", "value_field": "hours", "cumulative": true }),
            "cumulative",
        ),
        ("bar", json!({ "group_by": "hours" }), "group_by"),
        (
            "bar",
            json!({ "group_by": "run_on", "step": "fortnight" }),
            "step",
        ),
        (
            "pie",
            json!({ "group_by": "result", "split_by": "part" }),
            "split_by",
        ),
        (
            "pie",
            json!({ "group_by": "result", "measure": "max", "value_field": "hours" }),
            "measure",
        ),
        (
            "bar",
            json!({ "group_by": "result", "split_by": "result" }),
            "split_by",
        ),
        (
            "scatter",
            json!({ "x_field": "result", "y_field": "hours" }),
            "x_field",
        ),
        (
            "kpi",
            json!({ "measure": "sum", "value_field": "title" }),
            "value_field",
        ),
        (
            "bar",
            json!({ "group_by": "result", "filters": [{ "column": "result" }] }),
            "filters",
        ),
        (
            "bar",
            json!({ "group_by": "result", "filters": [{ "column": "title", "min": 1 }] }),
            "filters",
        ),
    ];
    for (kind, config, field) in cases {
        let (status, body) = add(&app, "X", kind, config.clone()).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{kind} {config}: {body}"
        );
        assert!(
            body["error"]["details"][field].is_string(),
            "{kind} {config}: {body}"
        );
    }
    // Normalized: a date group gets its default step; filters are tidied
    let chart = add_ok(
        &app,
        "Ok",
        "bar",
        json!({ "group_by": "run_on", "filters": [{ "column": "run_on", "min": "1/1/2027" }] }),
    )
    .await;
    assert_eq!(chart["config"]["step"], "month");
    assert_eq!(chart["config"]["filters"][0]["min"], "2027-01-01");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_column_values_for_filters(pool: PgPool) {
    let app = fixture(pool).await;
    let values = get(&app, "/api/item-types/tests/dashboard/values?column=result").await;
    assert_eq!(
        values,
        json!([
            { "key": "Pass", "label": "Pass", "count": 3 },
            { "key": "Fail", "label": "Fail", "count": 2 },
            { "key": null, "label": "(blank)", "count": 1 }
        ])
    );
    // Empty date steps are left out
    let months = get(
        &app,
        "/api/item-types/tests/dashboard/values?column=run_on&step=month",
    )
    .await;
    assert_eq!(months.as_array().unwrap().len(), 4);
    let (status, _) = send(
        &app,
        Method::GET,
        "/api/item-types/tests/dashboard/values?column=hours",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
