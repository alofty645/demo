//! Dashboard-wide filters on shared dashboards, and scheduled reports.
mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use plm_api::routes::dashboards::reports::{next_run, run_due};
use serde_json::{json, Value};
use sqlx::PgPool;

/// Suppliers (country) and Parts (material, weight, supplier link), plus a
/// shared dashboard with a chart on each table. Returns (app, dashboard id).
async fn fixture(pool: PgPool) -> (axum::Router, String) {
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
    let beta = create_record(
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
    for (code, material, weight, supplier) in [
        ("P-1", "Steel", 10, &acme),
        ("P-2", "Steel", 30, &beta),
        ("P-3", "Brass", 5, &acme),
    ] {
        create_record(
            &app,
            "parts",
            json!({ "item_code": code, "properties": { "material": material, "weight": weight },
                    "links": { "supplier": id(supplier) } }),
        )
        .await;
    }
    let dash = post_ok(&app, "/api/dashboards", json!({ "name": "Programme" })).await;
    let did = id(&dash).to_string();
    let charts = format!("/api/dashboards/{}/charts", did);
    post_ok(
        &app,
        &charts,
        json!({ "table": "parts", "title": "Parts", "kind": "kpi", "config": { "measure": "sum", "value_field": "weight" } }),
    )
    .await;
    post_ok(
        &app,
        &charts,
        json!({ "table": "suppliers", "title": "Suppliers", "kind": "kpi", "config": { "measure": "count" } }),
    )
    .await;
    (app, did)
}

fn page_uri(did: &str, filters: Value) -> String {
    let raw = filters.to_string();
    let encoded: String = raw
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect();
    format!("/api/dashboards/{}?filters={}", did, encoded)
}

#[sqlx::test(migrations = "./migrations")]
async fn test_dashboard_filters_apply_where_the_column_exists(pool: PgPool) {
    let (app, did) = fixture(pool).await;

    // Country: only Suppliers has it; the Parts chart is left alone and says so
    let page = get(
        &app,
        &page_uri(&did, json!([{ "column": "country", "values": ["UK"] }])),
    )
    .await;
    assert_eq!(page["filters"][0]["column"], "country");
    let c = page["charts"].as_array().unwrap();
    assert_eq!(c[0]["data"]["value"], 45.0, "{}", c[0]);
    assert_eq!(c[0]["skipped_filters"], json!(["country"]));
    assert_eq!(c[0]["filters"], json!([]));
    assert_eq!(c[1]["data"]["value"], 1.0);
    assert_eq!(c[1]["filters"][0]["column"], "country");

    // A link path narrows Parts by their supplier's country
    let page = get(
        &app,
        &page_uri(
            &did,
            json!([{ "column": "supplier.country", "values": ["UK"] }]),
        ),
    )
    .await;
    assert_eq!(page["charts"][0]["data"]["value"], 15.0);
    assert_eq!(page["charts"][1]["data"]["value"], 2.0);

    // Lifecycle state is on every table
    let page = get(
        &app,
        &page_uri(
            &did,
            json!([{ "column": "lifecycle_state", "values": ["Released"] }]),
        ),
    )
    .await;
    assert_eq!(page["charts"][0]["data"]["value"], 0.0);
    assert_eq!(page["charts"][1]["data"]["value"], 0.0);

    // A number range on Parts
    let page = get(
        &app,
        &page_uri(&did, json!([{ "column": "weight", "min": 8 }])),
    )
    .await;
    assert_eq!(page["charts"][0]["data"]["value"], 40.0);

    // A column no chart's table has, or a range on text, is refused
    let (status, body) = send(
        &app,
        Method::GET,
        &page_uri(&did, json!([{ "column": "colour", "values": ["Red"] }])),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    let (status, _) = send(
        &app,
        Method::GET,
        &page_uri(&did, json!([{ "column": "country", "min": 1 }])),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Values for a column, merged across the tables that have it
    let values = get(
        &app,
        &format!("/api/dashboards/{}/values?column=lifecycle_state", did),
    )
    .await;
    let draft = values
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["key"] == "Draft")
        .unwrap();
    assert_eq!(draft["count"], 5);
    let values = get(
        &app,
        &format!("/api/dashboards/{}/values?column=country", did),
    )
    .await;
    assert_eq!(values.as_array().unwrap().len(), 2);
    let (status, _) = send(
        &app,
        Method::GET,
        &format!("/api/dashboards/{}/values?column=colour", did),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_next_run_follows_local_time(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().to_utc();
    // Daily 08:00 London in winter (UTC+0), asked at 09:00 → tomorrow 08:00
    let n = next_run(
        &mut conn,
        "daily",
        "08:00",
        None,
        None,
        "Europe/London",
        at("2026-12-14T09:00:00Z"),
    )
    .await
    .unwrap();
    assert_eq!(n, at("2026-12-15T08:00:00Z"));
    // In summer London is UTC+1
    let n = next_run(
        &mut conn,
        "daily",
        "08:00",
        None,
        None,
        "Europe/London",
        at("2026-07-01T06:00:00Z"),
    )
    .await
    .unwrap();
    assert_eq!(n, at("2026-07-01T07:00:00Z"));
    // Weekly on Monday (14 Dec 2026 is a Monday), asked on Tuesday
    let n = next_run(
        &mut conn,
        "weekly",
        "07:30",
        Some(1),
        None,
        "UTC",
        at("2026-12-15T10:00:00Z"),
    )
    .await
    .unwrap();
    assert_eq!(n, at("2026-12-21T07:30:00Z"));
    // Weekdays: Friday evening → Monday
    let n = next_run(
        &mut conn,
        "weekdays",
        "07:00",
        None,
        None,
        "UTC",
        at("2026-12-18T20:00:00Z"),
    )
    .await
    .unwrap();
    assert_eq!(n, at("2026-12-21T07:00:00Z"));
    // Monthly on the 1st
    let n = next_run(
        &mut conn,
        "monthly",
        "06:00",
        None,
        Some(1),
        "UTC",
        at("2026-12-12T00:00:00Z"),
    )
    .await
    .unwrap();
    assert_eq!(n, at("2027-01-01T06:00:00Z"));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_scheduled_report_keeps_a_snapshot(pool: PgPool) {
    let (app, did) = fixture(pool.clone()).await;
    let schedules = format!("/api/dashboards/{}/schedules", did);

    // Bad input is refused
    for (body, field) in [
        (json!({ "name": "", "frequency": "daily" }), "name"),
        (json!({ "name": "R", "frequency": "hourly" }), "frequency"),
        (
            json!({ "name": "R", "time_of_day": "25:00" }),
            "time_of_day",
        ),
        (
            json!({ "name": "R", "frequency": "monthly", "day_of_month": 31 }),
            "day_of_month",
        ),
        (json!({ "name": "R", "timezone": "Mars/Base" }), "timezone"),
        (
            json!({ "name": "R", "recipients": ["not-an-email"] }),
            "recipients",
        ),
        (
            json!({ "name": "R", "filters": [{ "column": "colour", "values": ["x"] }] }),
            "filters",
        ),
    ] {
        let (status, err) = send(&app, Method::POST, &schedules, None, Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", err);
        assert!(err["error"]["details"][field].is_string(), "{}", err);
    }

    let (status, schedule) = send(
        &app,
        Method::POST,
        &schedules,
        None,
        Some(json!({
            "name": "Weekly UK review", "frequency": "weekly", "weekday": 1, "time_of_day": "07:30",
            "timezone": "Europe/London",
            "filters": [{ "column": "country", "values": ["UK"] }],
            "recipients": ["Exec@Example.com", "exec@example.com"]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", schedule);
    assert_eq!(schedule["recipients"], json!(["exec@example.com"]));
    assert!(schedule["next_run_at"].is_string());
    assert_eq!(schedule["created_by"], "Sam Lee");
    assert_eq!(schedule["weekday"], 1);
    assert_eq!(schedule["day_of_month"], Value::Null);
    assert_eq!(schedule["time_of_day"], "07:30");
    assert_eq!(schedule["timezone"], "Europe/London");
    let sid = id(&schedule).to_string();

    // Same name again is refused
    let (status, _) = send(
        &app,
        Method::POST,
        &schedules,
        None,
        Some(json!({ "name": "weekly uk REVIEW" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Nothing is due yet
    assert_eq!(run_due(&pool).await.unwrap(), 0);

    // Make it due, as if 07:30 Monday had passed; the scheduler takes it
    sqlx::query(
        "UPDATE report_schedules SET next_run_at = now() - interval '1 minute' WHERE id = $1::uuid",
    )
    .bind(&sid)
    .execute(&pool)
    .await
    .unwrap();
    // A record changes after; the snapshot must keep the old numbers
    assert_eq!(run_due(&pool).await.unwrap(), 1);
    assert_eq!(run_due(&pool).await.unwrap(), 0, "runs once");
    create_record(
        &app,
        "suppliers",
        json!({ "item_code": "GAMMA", "properties": { "country": "UK" } }),
    )
    .await;

    let schedule = get(&app, &schedules).await[0].clone();
    assert!(schedule["last_run_at"].is_string());
    assert_eq!(schedule["last_error"], Value::Null);
    let next: chrono::DateTime<chrono::Utc> =
        serde_json::from_value(schedule["next_run_at"].clone()).unwrap();
    assert!(next > chrono::Utc::now());

    let list = get(&app, &format!("/api/dashboards/{}/snapshots", did)).await;
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["schedule_name"], "Weekly UK review");
    assert_eq!(list[0]["delivery"], "off");
    assert!(list[0]["delivery_note"].is_string());
    assert_eq!(list[0]["created_by"], Value::Null);
    let snap = get(&app, &format!("/api/snapshots/{}", id(&list[0]))).await;
    assert_eq!(snap["title"], "Programme");
    assert_eq!(snap["content"]["charts"][1]["data"]["value"], 1.0);
    assert_eq!(snap["content"]["filters"][0]["column"], "country");
    // Live, the dashboard now counts GAMMA too
    let live = get(
        &app,
        &page_uri(&did, json!([{ "column": "country", "values": ["UK"] }])),
    )
    .await;
    assert_eq!(live["charts"][1]["data"]["value"], 2.0);

    // The owner (Sam) hears the report is ready, pointing at the snapshot
    let notes = get(&app, "/api/notifications").await;
    let note = notes["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "report_ready")
        .expect("report notification");
    assert_eq!(note["snapshot_id"], list[0]["id"]);
    assert_eq!(note["dashboard_id"].as_str(), Some(did.as_str()));

    // Run now, by hand: a second snapshot, no notification to oneself
    let (status, now) = send(
        &app,
        Method::POST,
        &format!("{}/{}/run", schedules, sid),
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", now);
    assert_eq!(now["created_by"], "Sam Lee");
    let notes = get(&app, "/api/notifications").await;
    let reports = notes["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["kind"] == "report_ready")
        .count();
    assert_eq!(reports, 1);

    // A hand-kept snapshot with today's filters
    let (status, kept) = send(
        &app,
        Method::POST,
        &format!("/api/dashboards/{}/snapshots", did),
        None,
        Some(json!({ "filters": [{ "column": "material", "values": ["Steel"] }], "timezone": "Europe/London" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", kept);
    assert_eq!(kept["schedule_id"], Value::Null);
    assert_eq!(kept["delivery_note"], Value::Null);

    // Pause: no next run; resume: a next run again
    let (status, paused) = send(
        &app,
        Method::PATCH,
        &format!("{}/{}", schedules, sid),
        None,
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", paused);
    assert_eq!(paused["next_run_at"], Value::Null);
    assert_eq!(paused["frequency"], "weekly");
    let (_, resumed) = send(
        &app,
        Method::PATCH,
        &format!("{}/{}", schedules, sid),
        None,
        Some(json!({ "enabled": true, "frequency": "monthly", "day_of_month": 2 })),
    )
    .await;
    assert!(resumed["next_run_at"].is_string(), "{}", resumed);
    assert_eq!(resumed["day_of_month"], 2);
    assert_eq!(resumed["weekday"], Value::Null);
    assert_eq!(resumed["timezone"], "Europe/London");

    // A removed column makes the run record an error and move on, not stop
    sqlx::query("UPDATE report_schedules SET filters = '[{\"column\":\"gone\",\"values\":[\"x\"]}]', next_run_at = now() - interval '1 minute' WHERE id = $1::uuid")
        .bind(&sid)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(run_due(&pool).await.unwrap(), 1);
    let schedule = get(&app, &schedules).await[0].clone();
    assert!(schedule["last_error"].is_string(), "{}", schedule);

    // Deleting the schedule keeps its snapshots; deleting the dashboard drops them
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("{}/{}", schedules, sid),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list = get(&app, &format!("/api/dashboards/{}/snapshots", did)).await;
    assert_eq!(list.as_array().unwrap().len(), 3);
    assert_eq!(list[2]["schedule_id"], Value::Null);
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/dashboards/{}", did),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &app,
        Method::GET,
        &format!("/api/snapshots/{}", id(&kept)),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
