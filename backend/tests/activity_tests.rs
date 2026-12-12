mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

async fn patch_name(app: &axum::Router, item: &Value, actor: &str, name: &str) -> Value {
    let (status, body) = send(
        app,
        Method::PATCH,
        &format!("/api/items/{}", item["id"].as_str().unwrap()),
        Some(actor),
        Some(json!({ "properties": { "name": name }, "expected_updated_at": item["updated_at"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    body
}

fn ids(page: &Value) -> Vec<String> {
    page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn test_activity_lists_newest_first(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    patch_name(&app, &bolt, PRIYA, "Bolt M8").await;

    let page = get(&app, "/api/activity").await;
    let entries = page["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(page["next_cursor"].is_null());
    let first = &entries[0];
    assert_eq!(first["action"], "UPDATE_FIELD");
    assert_eq!(first["user_name"], "Priya Shah");
    assert_eq!(first["user_id"], PRIYA);
    assert_eq!(first["item_code"], "PRT-001");
    assert_eq!(first["revision"], "A");
    assert_eq!(first["type_slug"], "parts");
    assert_eq!(first["type_name"], "Parts");
    assert_eq!(first["field_key"], "name");
    assert_eq!(first["old_value"], "Bolt");
    assert_eq!(first["new_value"], "Bolt M8");
    assert_eq!(entries[1]["action"], "CREATE");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_activity_filters_combine(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    create_type(
        &app,
        "Suppliers",
        "SUP",
        json!([{ "name": "Name", "data_type": "text" }]),
    )
    .await;
    let acme = create_item(
        &app,
        "suppliers",
        Some(PRIYA),
        json!({ "properties": { "name": "Acme" } }),
    )
    .await;
    patch_name(&app, &bolt, PRIYA, "Bolt M8").await;
    patch_name(&app, &acme, PRIYA, "Acme Ltd").await;
    post(&app, &acme["id"], "submit", PRIYA, None).await;

    // Type + user + action together
    let page = get(
        &app,
        &format!(
            "/api/activity?type=suppliers&user_id={}&action=UPDATE_FIELD,SUBMIT",
            PRIYA
        ),
    )
    .await;
    let actions: Vec<&str> = page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, vec!["SUBMIT", "UPDATE_FIELD"]);
    assert!(page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["item_code"] == "SUP-001"));

    // Record filter
    let page = get(&app, "/api/activity?item_code=prt-001").await;
    assert_eq!(page["entries"].as_array().unwrap().len(), 2);

    // Date range: nothing before the epoch, everything up to tomorrow
    let page = get(&app, "/api/activity?to=2000-01-01T00:00:00Z").await;
    assert_eq!(page["entries"].as_array().unwrap().len(), 0);
    let tomorrow = (chrono::Utc::now() + chrono::Duration::days(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let page = get(
        &app,
        &format!("/api/activity?from=2000-01-01T00:00:00Z&to={}", tomorrow),
    )
    .await;
    assert_eq!(page["entries"].as_array().unwrap().len(), 5);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_activity_text_search_matches_values(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    let edited = patch_name(&app, &bolt, SAM, "Titanium bolt").await;
    post(
        &app,
        &edited["id"],
        "submit",
        SAM,
        Some(json!({ "note": "For the flight build" })),
    )
    .await;

    let page = get(&app, "/api/activity?q=titanium").await;
    let entries = page["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["new_value"], "Titanium bolt");

    // Comments are searchable too
    let page = get(&app, "/api/activity?q=flight").await;
    assert_eq!(page["entries"][0]["action"], "SUBMIT");

    // LIKE wildcards are literal
    let page = get(&app, "/api/activity?q=%25").await;
    assert_eq!(page["entries"].as_array().unwrap().len(), 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_activity_cursor_stable_under_inserts(pool: PgPool) {
    let app = build_router(pool);
    let mut bolt = parts_with_bolt(&app).await;
    // 1 CREATE + 54 edits = 55 rows: a full page of 50 and 5 more
    for n in 0..54 {
        bolt = patch_name(&app, &bolt, SAM, &format!("Bolt {}", n)).await;
    }

    let page1 = get(&app, "/api/activity").await;
    assert_eq!(page1["entries"].as_array().unwrap().len(), 50);
    let cursor = page1["next_cursor"].as_str().unwrap().to_string();

    // New activity arrives between page loads
    for n in 0..3 {
        bolt = patch_name(&app, &bolt, PRIYA, &format!("Late {}", n)).await;
    }

    let page2 = get(&app, &format!("/api/activity?cursor={}", cursor)).await;
    let ids2 = ids(&page2);
    assert_eq!(ids2.len(), 5);
    assert!(page2["next_cursor"].is_null());
    let ids1 = ids(&page1);
    assert!(ids2.iter().all(|id| !ids1.contains(id)), "pages overlap");
    assert_eq!(page2["entries"][4]["action"], "CREATE");
    assert!(page2["entries"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["user_name"] == "Sam Lee"));

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/activity?cursor=not-a-cursor",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_activity_csv_export_header(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    patch_name(&app, &bolt, SAM, "Bolt, M8 \"fine\"").await;
    patch_name(
        &app,
        &get(
            &app,
            &format!("/api/items/{}", bolt["id"].as_str().unwrap()),
        )
        .await,
        SAM,
        "=HYPERLINK(\"x\")",
    )
    .await;

    let (status, csv) = send_raw(
        &app,
        Method::GET,
        "/api/activity?format=csv&type=parts",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut lines = csv.lines();
    assert_eq!(
        lines.next().unwrap(),
        "time,user,action,table,record,revision,field,old,new,comment"
    );
    let rows: Vec<&str> = lines.collect();
    assert_eq!(rows.len(), 3);
    assert!(rows[0].contains(",Sam Lee,UPDATE_FIELD,Parts,PRT-001,A,name,"));
    // Quoted commas/quotes, and formulas defused
    assert!(rows[0].contains("\"Bolt, M8 \"\"fine\"\"\""));
    assert!(rows[0].contains("\"'=HYPERLINK(\"\"x\"\")\""));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_activity_survives_deleted_field(pool: PgPool) {
    let app = build_router(pool);
    let parts = create_type(
        &app,
        "Parts",
        "PRT",
        json!([{ "name": "Name", "data_type": "text" }, { "name": "Finish", "data_type": "text" }]),
    )
    .await;
    let bolt = create_item(
        &app,
        "parts",
        Some(SAM),
        json!({ "properties": { "name": "Bolt" } }),
    )
    .await;
    // Set then clear "finish" so the field is unused and can be deleted
    let (_, edited) = send(
        &app,
        Method::PATCH,
        &format!("/api/items/{}", bolt["id"].as_str().unwrap()),
        Some(SAM),
        Some(json!({ "properties": { "finish": "Zinc" }, "expected_updated_at": bolt["updated_at"] })),
    )
    .await;
    let (status, _) = send(
        &app,
        Method::PATCH,
        &format!("/api/items/{}", bolt["id"].as_str().unwrap()),
        Some(SAM),
        Some(json!({ "properties": { "finish": null }, "expected_updated_at": edited["updated_at"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let finish = parts["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "finish")
        .unwrap();
    let (status, body) = send(
        &app,
        Method::DELETE,
        &format!(
            "/api/item-types/parts/fields/{}",
            finish["id"].as_str().unwrap()
        ),
        None,
        None,
    )
    .await;
    assert!(status.is_success(), "{} {}", status, body);

    let page = get(&app, "/api/activity?q=zinc").await;
    let entries = page["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().all(|e| e["field_key"] == "finish"));
}
