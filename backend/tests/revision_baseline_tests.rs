mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

/// Suppliers (Acme, Bolt Co) and Parts with Name, Mass and a multi-record
/// Suppliers link. Parts: Bolt (linked to Acme) and Nut.
struct Fixture {
    app: axum::Router,
    acme: Value,
    boltco: Value,
    bolt: Value,
    nut: Value,
}

async fn fixture(pool: PgPool) -> Fixture {
    let app = build_router(pool);
    let suppliers = create_table(
        &app,
        json!({ "name": "Suppliers", "code_prefix": "SUP", "fields": [{ "name": "Name", "data_type": "text" }] }),
    )
    .await;
    let acme = create_record(
        &app,
        "suppliers",
        json!({ "properties": { "name": "Acme" } }),
    )
    .await;
    let boltco = create_record(
        &app,
        "suppliers",
        json!({ "properties": { "name": "Bolt Co" } }),
    )
    .await;
    create_table(
        &app,
        json!({
            "name": "Parts",
            "code_prefix": "PRT",
            "fields": [
                { "name": "Name", "data_type": "text" },
                { "name": "Mass", "data_type": "number" },
                { "name": "Suppliers", "data_type": "record_link",
                  "config": { "target_item_type_id": suppliers["id"], "allow_multiple": true } }
            ]
        }),
    )
    .await;
    let bolt = create_item(
        &app,
        "parts",
        Some(SAM),
        json!({ "properties": { "name": "Bolt", "mass": 5 }, "links": { "suppliers": [acme["id"]] } }),
    )
    .await;
    let nut = create_item(
        &app,
        "parts",
        Some(SAM),
        json!({ "properties": { "name": "Nut", "mass": 1 } }),
    )
    .await;
    Fixture {
        app,
        acme,
        boltco,
        bolt,
        nut,
    }
}

/// Release a record (submit by Sam, approve by Priya) and revise it.
async fn release_and_revise(app: &axum::Router, item: &Value) -> Value {
    let (s, b) = post(app, &item["id"], "submit", SAM, None).await;
    assert_eq!(s, StatusCode::OK, "{}", b);
    let (s, b) = post(app, &item["id"], "approve", PRIYA, None).await;
    assert_eq!(s, StatusCode::OK, "{}", b);
    let (s, b) = post(app, &item["id"], "revise", JORDAN, None).await;
    assert_eq!(s, StatusCode::OK, "{}", b);
    b
}

fn change<'a>(changes: &'a Value, key: &str) -> &'a Value {
    changes
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["key"] == key)
        .unwrap_or_else(|| panic!("no change for {key} in {changes}"))
}

#[sqlx::test(migrations = "./migrations")]
async fn test_revision_history_lists_who_and_when(pool: PgPool) {
    let f = fixture(pool).await;
    let rev_b = release_and_revise(&f.app, &f.bolt).await;
    let (s, rev_b) = patch_item(
        &f.app,
        &rev_b,
        json!({ "properties": { "mass": 6 }, "links": { "suppliers": [f.acme["id"], f.boltco["id"]] } }),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{}", rev_b);

    let history = get(&f.app, &format!("/api/items/{}/revisions", id(&rev_b))).await;
    let history = history.as_array().unwrap();
    assert_eq!(history.len(), 2);

    assert_eq!(history[0]["revision"], "A");
    assert_eq!(history[0]["created_by"], "Sam Lee");
    assert_eq!(history[0]["released_by"], "Priya Shah");
    assert!(history[0]["released_at"].is_string());
    assert!(history[0]["changes_from_previous"].is_null());

    assert_eq!(history[1]["revision"], "B");
    assert_eq!(history[1]["created_by"], "Jordan Taylor");
    assert_eq!(history[1]["is_latest"], true);
    assert!(history[1]["released_by"].is_null());
    assert_eq!(history[1]["changes_from_previous"], 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_compare_two_revisions_shows_field_and_link_changes(pool: PgPool) {
    let f = fixture(pool).await;
    let rev_b = release_and_revise(&f.app, &f.bolt).await;
    let (s, rev_b) = patch_item(
        &f.app,
        &rev_b,
        json!({ "properties": { "mass": 6 }, "links": { "suppliers": [f.acme["id"], f.boltco["id"]] } }),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{}", rev_b);

    let cmp = get(
        &f.app,
        &format!("/api/items/compare?from={}&to={}", id(&f.bolt), id(&rev_b)),
    )
    .await;
    assert_eq!(cmp["from"]["revision"], "A");
    assert_eq!(cmp["to"]["revision"], "B");
    let changes = &cmp["changes"];
    assert_eq!(changes.as_array().unwrap().len(), 2, "{changes}");

    let mass = change(changes, "mass");
    assert_eq!(mass["kind"], "field");
    assert_eq!(mass["name"], "Mass");
    assert_eq!(mass["before"].as_f64(), Some(5.0));
    assert_eq!(mass["after"].as_f64(), Some(6.0));

    let links = change(changes, "suppliers");
    assert_eq!(links["kind"], "link");
    assert_eq!(links["before"].as_array().unwrap().len(), 1);
    let after: Vec<&str> = links["after"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["label"].as_str().unwrap())
        .collect();
    assert_eq!(after, vec!["Acme", "Bolt Co"]);
    assert_eq!(links["after"][1]["item_code"], f.boltco["item_code"]);

    // Same revision against itself: nothing changed
    let same = get(
        &f.app,
        &format!("/api/items/compare?from={}&to={}", id(&rev_b), id(&rev_b)),
    )
    .await;
    assert_eq!(same["changes"], json!([]));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_compare_refuses_records_from_different_tables(pool: PgPool) {
    let f = fixture(pool).await;
    let (s, body) = send(
        &f.app,
        Method::GET,
        &format!("/api/items/compare?from={}&to={}", id(&f.bolt), id(&f.acme)),
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{}", body);

    let (s, _) = send(
        &f.app,
        Method::GET,
        &format!(
            "/api/items/compare?from={}&to=00000000-0000-7000-8000-00000000ffff",
            id(&f.bolt)
        ),
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

async fn create_baseline(app: &axum::Router, slug: &str, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        &format!("/api/item-types/{slug}/baselines"),
        Some(PRIYA),
        Some(body),
    )
    .await
}

#[sqlx::test(migrations = "./migrations")]
async fn test_table_baseline_freezes_values_and_compares_with_today(pool: PgPool) {
    let f = fixture(pool).await;
    let (s, baseline) = create_baseline(
        &f.app,
        "parts",
        json!({ "name": "Build 1", "description": "First prototype build" }),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{}", baseline);
    assert_eq!(baseline["scope"], "table");
    assert_eq!(baseline["record_count"], 2);
    assert_eq!(baseline["created_by"], "Priya Shah");
    assert_eq!(baseline["type_slug"], "parts");
    let bid = id(&baseline).to_string();

    // After the baseline: Nut's Draft is edited in place, Bolt is revised, a Washer is added
    let nut = get_item(&f.app, id(&f.nut)).await;
    let (s, _) = patch_item(&f.app, &nut, json!({ "properties": { "mass": 2 } })).await;
    assert_eq!(s, StatusCode::OK);
    let bolt_b = release_and_revise(&f.app, &f.bolt).await;
    create_item(
        &f.app,
        "parts",
        Some(SAM),
        json!({ "properties": { "name": "Washer" } }),
    )
    .await;

    // The baseline still holds the old values, though Nut's Draft changed in place
    let detail = get(&f.app, &format!("/api/baselines/{bid}")).await;
    let entries = detail["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    let nut_then = entries.iter().find(|e| e["label"] == "Nut").unwrap();
    assert_eq!(nut_then["properties"]["mass"].as_f64(), Some(1.0));
    let bolt_then = entries.iter().find(|e| e["label"] == "Bolt").unwrap();
    assert_eq!(bolt_then["revision"], "A");
    assert_eq!(bolt_then["lifecycle_state"], "Draft");
    assert_eq!(bolt_then["links"]["suppliers"][0]["label"], "Acme");
    assert!(detail["fields"].as_array().unwrap().len() >= 3);

    let cmp = get(&f.app, &format!("/api/baselines/{bid}/compare")).await;
    assert_eq!(
        cmp["counts"],
        json!({ "changed": 2, "added": 1, "removed": 0, "unchanged": 0 })
    );
    let rows = cmp["rows"].as_array().unwrap();
    let row = |label: &str| rows.iter().find(|r| r["label"] == label).unwrap();
    assert_eq!(row("Nut")["status"], "changed");
    assert_eq!(
        change(&row("Nut")["changes"], "mass")["after"].as_f64(),
        Some(2.0)
    );
    // Bolt: new revision, same values
    assert_eq!(row("Bolt")["status"], "changed");
    assert_eq!(row("Bolt")["baseline"]["revision"], "A");
    assert_eq!(row("Bolt")["current"]["revision"], "B");
    assert_eq!(row("Bolt")["current"]["item_id"], bolt_b["id"]);
    assert_eq!(row("Bolt")["changes"], json!([]));
    assert_eq!(row("Washer")["status"], "added");
    assert!(row("Washer")["baseline"].is_null());
    // Changed rows come first
    assert_eq!(rows[0]["status"], "changed");
    assert_eq!(rows[2]["status"], "added");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_selection_baseline_ignores_records_outside_it(pool: PgPool) {
    let f = fixture(pool).await;
    let (s, baseline) = create_baseline(
        &f.app,
        "parts",
        json!({ "name": "Bolt only", "item_ids": [f.bolt["id"]] }),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{}", baseline);
    assert_eq!(baseline["scope"], "selection");
    assert_eq!(baseline["record_count"], 1);

    create_item(
        &f.app,
        "parts",
        Some(SAM),
        json!({ "properties": { "name": "Washer" } }),
    )
    .await;
    let cmp = get(&f.app, &format!("/api/baselines/{}/compare", id(&baseline))).await;
    assert_eq!(
        cmp["counts"],
        json!({ "changed": 0, "added": 0, "removed": 0, "unchanged": 1 })
    );

    // Listed newest first, filterable by table
    let list = get(&f.app, "/api/baselines?type=parts").await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let list = get(&f.app, "/api/baselines?type=suppliers").await;
    assert_eq!(list, json!([]));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_baseline_validation(pool: PgPool) {
    let f = fixture(pool).await;

    let (s, body) = create_baseline(&f.app, "parts", json!({ "name": "  " })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    assert!(body["error"]["details"]["name"].is_string());

    let (s, body) = create_baseline(&f.app, "parts", json!({ "name": "X", "item_ids": [] })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);

    // A record from another table
    let (s, body) = create_baseline(
        &f.app,
        "parts",
        json!({ "name": "X", "item_ids": [f.acme["id"]] }),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    assert!(body["error"]["details"]["item_ids"].is_string());

    let (s, _) = create_baseline(&f.app, "parts", json!({ "name": "Build 1" })).await;
    assert_eq!(s, StatusCode::OK);
    let (s, body) = create_baseline(&f.app, "parts", json!({ "name": " build 1 " })).await;
    assert_eq!(s, StatusCode::CONFLICT, "{}", body);
    // Same name on another table is fine
    let (s, _) = create_baseline(&f.app, "suppliers", json!({ "name": "Build 1" })).await;
    assert_eq!(s, StatusCode::OK);

    // An empty table has nothing to baseline
    create_table(
        &f.app,
        json!({ "name": "Tests", "code_prefix": "TST", "fields": [{ "name": "Name", "data_type": "text" }] }),
    )
    .await;
    let (s, _) = create_baseline(&f.app, "tests", json!({ "name": "Empty" })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    let (s, _) = send(
        &f.app,
        Method::GET,
        "/api/baselines/00000000-0000-7000-8000-00000000ffff",
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_baseline_writes_audit_and_outbox_in_one_transaction(pool: PgPool) {
    let f = fixture(pool.clone()).await;
    let (s, baseline) = create_baseline(&f.app, "parts", json!({ "name": "Build 1" })).await;
    assert_eq!(s, StatusCode::OK);

    let audit = get(&f.app, &format!("/api/items/{}/audit", id(&f.bolt))).await;
    let row = audit
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "BASELINE")
        .expect("BASELINE audit row");
    assert_eq!(row["changed_by"], "Priya Shah");
    assert_eq!(row["comment"], "Build 1");
    assert_eq!(row["new_value"]["baseline_id"], baseline["id"]);

    let activity = get(&f.app, "/api/activity?action=BASELINE").await;
    assert_eq!(activity["entries"].as_array().unwrap().len(), 2);

    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM outbox_events WHERE aggregate_type = 'baseline' AND event_type = 'BASELINE_CREATED'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(events, 1);
}
