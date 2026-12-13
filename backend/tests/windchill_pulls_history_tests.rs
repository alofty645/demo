//! Scheduled Windchill pulls (whole sets copied in on each sync) and
//! "history" charts (values over time rebuilt from the audit log).

mod common;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::{
    auth::AuthMode,
    build_router, build_router_with,
    windchill::{mock::MockWindchill, sync, WindchillClient, WindchillConfig, WindchillState},
};
use serde_json::{json, Value};
use sqlx::PgPool;

const USER: &str = "plm-reader";
const PASSWORD: &str = "s3cret-pw";

async fn setup(pool: PgPool) -> (axum::Router, MockWindchill, Arc<WindchillClient>) {
    let mock = MockWindchill::new(USER, PASSWORD);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = mock.router();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let url = format!("http://{addr}/Windchill");
    let config = WindchillConfig::from_lookup(|k| match k {
        "WINDCHILL_URL" => Some(url.clone()),
        "WINDCHILL_USER" => Some(USER.to_string()),
        "WINDCHILL_PASSWORD" => Some(PASSWORD.to_string()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    let wc = Arc::new(WindchillClient::new(config).unwrap());
    let app = build_router_with(pool, AuthMode::Demo, WindchillState(Some(wc.clone())));
    (app, mock, wc)
}

async fn table_count(pool: &PgPool, slug: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM items i JOIN item_types t ON t.id = i.item_type_id WHERE t.slug = $1 AND i.is_latest",
    )
    .bind(slug)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn test_pull_copies_in_whole_sets(pool: PgPool) {
    let (app, mock, wc) = setup(pool.clone()).await;

    // Preview reads Windchill live
    let (status, all_cns) = send(
        &app,
        Method::POST,
        "/api/windchill/pulls/preview",
        None,
        Some(json!({ "type": "change_notice" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", all_cns);
    let cn_count = all_cns["count"].as_i64().unwrap();
    assert!(cn_count > 0);
    let (_, released_brk) = send(
        &app,
        Method::POST,
        "/api/windchill/pulls/preview",
        None,
        Some(json!({ "type": "part", "number_prefix": "BRK", "state": "released" })),
    )
    .await;
    let brk_count = released_brk["count"].as_i64().unwrap();
    assert!(brk_count > 0, "{}", released_brk);
    for ex in released_brk["examples"].as_array().unwrap() {
        assert!(ex["number"].as_str().unwrap().starts_with("BRK"));
        assert_eq!(ex["state"], "Released");
    }

    // Bad input
    for (body, field) in [
        (json!({ "name": "", "type": "part" }), "name"),
        (json!({ "name": "X", "type": "widget" }), "type"),
        (
            json!({ "name": "X", "type": "part", "number_prefix": "a' or 1 eq 1" }),
            "number_prefix",
        ),
        (
            json!({ "name": "X", "type": "part", "max_objects": 0 }),
            "max_objects",
        ),
    ] {
        let (status, err) =
            send(&app, Method::POST, "/api/windchill/pulls", None, Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", err);
        assert!(err["error"]["details"][field].is_string(), "{}", err);
    }

    let cns = post_ok(
        &app,
        "/api/windchill/pulls",
        json!({ "name": "All change notices", "type": "change_notice" }),
    )
    .await;
    assert_eq!(cns["type"], "change_notice");
    assert_eq!(cns["created_by"], "Sam Lee");
    let brk = post_ok(
        &app,
        "/api/windchill/pulls",
        json!({ "name": "Released brackets", "type": "part", "number_prefix": "BRK", "state": "released" }),
    )
    .await;
    assert_eq!(brk["state"], "RELEASED");
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/windchill/pulls",
        None,
        Some(json!({ "name": "all CHANGE notices", "type": "part" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // A sync copies both sets in
    let run = sync::sync_now(&pool, &wc, "manual", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(run.status, "ok", "{:?}", run);
    assert_eq!(run.added as i64, cn_count + brk_count);
    assert_eq!(
        table_count(&pool, "windchill-change-notices").await,
        cn_count
    );
    assert_eq!(table_count(&pool, "windchill-parts").await, brk_count);
    let pulls = get(&app, "/api/windchill/pulls").await;
    let listed = pulls
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "All change notices")
        .unwrap();
    assert_eq!(listed["last_found"].as_i64(), Some(cn_count));
    assert_eq!(listed["last_added"].as_i64(), Some(cn_count));

    // Nothing changed: nothing written
    let run = sync::sync_now(&pool, &wc, "schedule", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((run.added, run.changed), (0, 0), "{}", run.details);

    // A change notice moves on in Windchill: the next sync updates its copy
    let first_cn: String = sqlx::query_scalar(
        "SELECT i.item_code FROM items i JOIN item_types t ON t.id = i.item_type_id WHERE t.slug = 'windchill-change-notices' ORDER BY i.item_code LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(mock.change(&first_cn, "state"));
    let run = sync::sync_now(&pool, &wc, "schedule", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((run.added, run.changed), (0, 1));
    assert_eq!(run.details["changed"][0]["number"], first_cn.as_str());

    // Paused pulls don't run; deleting keeps the records
    let (status, paused) = send(
        &app,
        Method::PATCH,
        &format!("/api/windchill/pulls/{}", id(&brk)),
        None,
        Some(json!({ "enabled": false, "number_prefix": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", paused);
    assert_eq!(paused["number_prefix"], Value::Null);
    assert_eq!(paused["state"], "RELEASED");
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/windchill/pulls/{}", id(&cns)),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let run = sync::sync_now(&pool, &wc, "schedule", None)
        .await
        .unwrap()
        .unwrap();
    // The copied records are refreshed as before; no pull runs
    assert_eq!(run.added, 0);
    assert_eq!(
        table_count(&pool, "windchill-change-notices").await,
        cn_count
    );

    // Change notices charted over time by their Windchill state
    let (status, chart) = send(
        &app,
        Method::POST,
        "/api/item-types/windchill-change-notices/dashboard/preview?tz=UTC",
        None,
        Some(json!({ "kind": "history", "config": { "group_by": "state" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", chart);
    let buckets = chart["data"]["buckets"].as_array().unwrap();
    assert_eq!(buckets.last().unwrap()["count"].as_i64(), Some(cn_count));
    assert!(chart["data"]["series"].as_array().unwrap().len() >= 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_pulls_need_windchill(pool: PgPool) {
    let app = build_router(pool);
    let (status, _) = send(&app, Method::GET, "/api/windchill/pulls", None, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

/// Moves every audit row and creation time of a record back `days`.
async fn age(pool: &PgPool, code: &str, action: &str, days: i32) {
    sqlx::query(
        r#"UPDATE audit_logs SET changed_at = changed_at - make_interval(days => $3)
           WHERE action = $2 AND item_id IN (SELECT id FROM items WHERE item_code = $1)"#,
    )
    .bind(code)
    .bind(action)
    .bind(days)
    .execute(pool)
    .await
    .unwrap();
    if action == "CREATE" {
        sqlx::query(
            "UPDATE items SET created_at = created_at - make_interval(days => $2) WHERE item_code = $1",
        )
        .bind(code)
        .bind(days)
        .execute(pool)
        .await
        .unwrap();
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn test_history_rebuilds_past_days(pool: PgPool) {
    let app = build_router(pool.clone());
    create_table(
        &app,
        json!({ "name": "Risks", "id_mode": "user", "fields": [
            { "name": "Status", "data_type": "enum", "config": { "options": ["Open", "Mitigated", "Closed"] } },
            { "name": "Cost", "data_type": "number" },
            { "name": "Due", "data_type": "date" }
        ]}),
    )
    .await;
    let r1 = create_record(
        &app,
        "risks",
        json!({ "item_code": "R-1", "properties": { "status": "Open", "cost": 10 } }),
    )
    .await;
    create_record(
        &app,
        "risks",
        json!({ "item_code": "R-2", "properties": { "status": "Open", "cost": 5 } }),
    )
    .await;
    // R-1 is closed (and re-costed) two days after it was created
    let (status, _) = patch_item(
        &app,
        &r1,
        json!({ "properties": { "status": "Closed", "cost": 30 } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // R-2 only exists from yesterday
    age(&pool, "R-1", "CREATE", 3).await;
    age(&pool, "R-1", "UPDATE_FIELD", 1).await;
    age(&pool, "R-2", "CREATE", 1).await;

    let preview = |config: Value| {
        let app = app.clone();
        async move {
            send(
                &app,
                Method::POST,
                "/api/item-types/risks/dashboard/preview?tz=UTC",
                None,
                Some(json!({ "kind": "history", "config": config })),
            )
            .await
        }
    };

    let (status, by_status) = preview(json!({ "group_by": "status" })).await;
    assert_eq!(status, StatusCode::OK, "{}", by_status);
    let data = &by_status["data"];
    let series: Vec<&str> = data["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"].as_str().unwrap())
        .collect();
    // Choice order, not size order
    assert_eq!(series, ["Open", "Closed"]);
    let b = data["buckets"].as_array().unwrap();
    assert_eq!(b.len(), 4, "{}", data);
    let parts = |i: usize| -> (i64, i64) {
        (
            b[i]["parts"][0]["count"].as_i64().unwrap(),
            b[i]["parts"][1]["count"].as_i64().unwrap(),
        )
    };
    // 3 and 2 days ago: R-1 open; yesterday: R-1 closed, R-2 open; today the same
    assert_eq!(b[0]["count"], 1);
    assert_eq!(parts(0), (1, 0));
    assert_eq!(parts(1), (1, 0));
    assert_eq!(b[2]["count"], 2);
    assert_eq!(parts(2), (1, 1));
    assert_eq!(parts(3), (1, 1));
    assert_eq!(data["group"]["step"], "day");

    // Total cost over time: 10, 10, 35, 35
    let (_, cost) = preview(json!({ "measure": "sum", "value_field": "cost" })).await;
    let values: Vec<f64> = cost["data"]["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["value"].as_f64().unwrap())
        .collect();
    assert_eq!(values, [10.0, 10.0, 35.0, 35.0]);

    // Lifecycle state over time; chart filters choose records by today's values
    let (_, life) = preview(json!({
        "group_by": "lifecycle_state",
        "filters": [{ "column": "status", "values": ["Closed"] }]
    }))
    .await;
    let d = &life["data"];
    assert_eq!(d["series"][0]["key"], "Draft");
    assert_eq!(d["records"], 1);
    assert_eq!(d["buckets"][0]["count"], 1);

    // Only own text/choice/yes-no columns split, only numbers measure
    let (status, err) = send(
        &app,
        Method::POST,
        "/api/item-types/risks/dashboard/charts",
        None,
        Some(json!({ "title": "x", "kind": "history", "config": { "group_by": "cost" } })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", err);
    assert!(err["error"]["details"]["group_by"].is_string());
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/item-types/risks/dashboard/charts",
        None,
        Some(json!({ "title": "x", "kind": "history", "config": { "measure": "sum", "value_field": "due" } })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // A saved history chart shows on the table's dashboard, and on a shared one
    let chart = post_ok(
        &app,
        "/api/item-types/risks/dashboard/charts",
        json!({ "title": "Risks by status over time", "kind": "history", "config": { "group_by": "status" } }),
    )
    .await;
    assert_eq!(chart["kind"], "history");
    let tab = get(&app, "/api/item-types/risks/dashboard?tz=UTC").await;
    let saved = tab["charts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "history")
        .unwrap();
    assert_eq!(saved["data"]["buckets"].as_array().unwrap().len(), 4);
    let dash = post_ok(&app, "/api/dashboards", json!({ "name": "Risks" })).await;
    post_ok(
        &app,
        &format!("/api/dashboards/{}/charts", id(&dash)),
        json!({ "table": "risks", "title": "Over time", "kind": "history", "config": { "group_by": "status" } }),
    )
    .await;
    let shared = get(&app, &format!("/api/dashboards/{}?tz=UTC", id(&dash))).await;
    assert_eq!(
        shared["charts"][0]["data"]["buckets"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
}
