//! Windchill references against the stand-in Windchill (`windchill::mock`),
//! served on a local port so the real HTTP client is exercised end to end.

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

async fn start_mock() -> (MockWindchill, String) {
    let mock = MockWindchill::new(USER, PASSWORD);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = mock.router();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (mock, format!("http://{addr}/Windchill"))
}

fn client(url: &str, password: &str) -> Arc<WindchillClient> {
    let config = WindchillConfig::from_lookup(|k| match k {
        "WINDCHILL_URL" => Some(url.to_string()),
        "WINDCHILL_USER" => Some(USER.to_string()),
        "WINDCHILL_PASSWORD" => Some(password.to_string()),
        "WINDCHILL_LINK_URL" => Some("https://plm.example.com/Windchill".to_string()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    Arc::new(WindchillClient::new(config).unwrap())
}

struct Setup {
    app: axum::Router,
    mock: MockWindchill,
    wc: Arc<WindchillClient>,
}

async fn setup(pool: PgPool) -> Setup {
    let (mock, url) = start_mock().await;
    let wc = client(&url, PASSWORD);
    let app = build_router_with(pool, AuthMode::Demo, WindchillState(Some(wc.clone())));
    Setup { app, mock, wc }
}

/// A Builds table with a "Windchill part" column showing revision and state.
async fn builds_with_windchill_column(app: &axum::Router) -> Value {
    create_type(
        app,
        "Builds",
        "BLD",
        json!([{ "name": "Name", "data_type": "text" }]),
    )
    .await;
    let (status, fields) = send(
        app,
        Method::POST,
        "/api/item-types/builds/windchill-columns",
        None,
        Some(json!({ "name": "Windchill part", "type": "part", "show": ["wc_revision", "state"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", fields);
    fields
}

async fn resolve(app: &axum::Router, number: &str) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        "/api/windchill/resolve",
        Some(SAM),
        Some(json!({ "type": "part", "number": number })),
    )
    .await
}

#[sqlx::test(migrations = "./migrations")]
async fn test_search_and_resolve_mirror_a_part(pool: PgPool) {
    let s = setup(pool).await;

    let hits = get(&s.app, "/api/windchill/search?type=part&q=brk-100").await;
    let hits = hits.as_array().unwrap();
    assert!(!hits.is_empty());
    assert_eq!(hits[0]["number"], "BRK-1001");
    assert!(hits[0]["item_id"].is_null(), "not mirrored yet");
    // BRK-1001 is on revision B in Windchill: the latest version wins
    assert!(hits[0]["revision"].as_str().unwrap().starts_with("B."));
    assert!(hits[0]["url"].as_str().unwrap().starts_with(
        "https://plm.example.com/Windchill/app/#ptc1/tcomp/infoPage?oid=OR%3Awt.part.WTPart%3A"
    ));

    let (status, hit) = resolve(&s.app, "BRK-1001").await;
    assert_eq!(status, StatusCode::OK, "{}", hit);
    assert_eq!(hit["created"], true);
    let item = get_item(&s.app, hit["item_id"].as_str().unwrap()).await;
    assert_eq!(item["item_code"], "BRK-1001");
    assert_eq!(item["lifecycle_state"], "Released");
    assert_eq!(item["properties"]["name"], "Pump mounting bracket");
    assert_eq!(item["properties"]["state"], "Released");
    assert_eq!(item["properties"]["change_notice"], "CN-24001");
    assert!(item["external_id"]
        .as_str()
        .unwrap()
        .starts_with("OR:wt.part.WTPart:"));
    assert!(item["external_url"]
        .as_str()
        .unwrap()
        .contains("infoPage?oid="));
    assert_eq!(item["item_type"]["slug"], "windchill-parts");

    // Resolving again finds the same record
    let (_, again) = resolve(&s.app, "brk-1001").await;
    assert_eq!(again["item_id"], hit["item_id"]);
    let hits = get(&s.app, "/api/windchill/search?type=part&q=BRK-1001").await;
    assert_eq!(hits[0]["item_id"], hit["item_id"]);

    let (status, _) = resolve(&s.app, "NOPE-1").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Characters that could change the OData filter are refused before any request
    let (status, body) = resolve(&s.app, "x' or Name ne 'y").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    // Search text is escaped, not refused
    let hits = get(&s.app, "/api/windchill/search?type=part&q=o'brien").await;
    assert!(hits.as_array().unwrap().is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn test_windchill_column_links_and_looks_up(pool: PgPool) {
    let s = setup(pool).await;
    let fields = builds_with_windchill_column(&s.app).await;
    let keys: Vec<&str> = fields
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        vec![
            "windchill_part",
            "windchill_part_revision",
            "windchill_part_state"
        ]
    );

    let (_, hit) = resolve(&s.app, "VLV-4001").await;
    let build = create_item(
        &s.app,
        "builds",
        Some(SAM),
        json!({ "properties": { "name": "Skid 1" }, "links": { "windchill_part": hit["item_id"] } }),
    )
    .await;
    let link = &build["links"]["windchill_part"];
    assert_eq!(link["target_item_code"], "VLV-4001");
    assert_eq!(link["display_value"], "Gate valve DN50");
    assert!(link["target_external_url"]
        .as_str()
        .unwrap()
        .contains("infoPage"));
    assert_eq!(build["lookups"]["windchill_part_state"], "Released");
    assert!(build["lookups"]["windchill_part_revision"]
        .as_str()
        .unwrap()
        .starts_with("A."));

    // Bad requests
    let (status, _) = send(
        &s.app,
        Method::POST,
        "/api/item-types/builds/windchill-columns",
        None,
        Some(json!({ "name": "Doc", "type": "drawing" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = send(
        &s.app,
        Method::POST,
        "/api/item-types/builds/windchill-columns",
        None,
        Some(json!({ "name": "Doc", "type": "document", "show": ["password"] })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_windchill_records_are_read_only(pool: PgPool) {
    let s = setup(pool).await;
    let (_, hit) = resolve(&s.app, "BRK-1002").await;
    let item = get_item(&s.app, hit["item_id"].as_str().unwrap()).await;

    let (status, body) = patch_item(&s.app, &item, json!({ "properties": { "name": "x" } })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "RECORD_LOCKED");
    assert!(body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Change them in Windchill"));

    for action in ["revise", "submit"] {
        let (status, body) = post(&s.app, &item["id"], action, SAM, None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{action}: {body}");
    }
    let (status, _) = send(
        &s.app,
        Method::POST,
        "/api/item-types/windchill-parts/items",
        None,
        Some(json!({ "item_code": "X-1", "properties": { "name": "x" } })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = send(
        &s.app,
        Method::POST,
        "/api/item-types/windchill-parts/fields",
        None,
        Some(json!({ "name": "Notes", "data_type": "text" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_sync_flags_links_when_windchill_revises(pool: PgPool) {
    let s = setup(pool.clone()).await;
    builds_with_windchill_column(&s.app).await;
    let (_, hit) = resolve(&s.app, "FST-2002").await;
    // Created by Jordan, so Jordan hears about the change
    let build = create_item(
        &s.app,
        "builds",
        Some(JORDAN),
        json!({ "properties": { "name": "Skid 2" }, "links": { "windchill_part": hit["item_id"] } }),
    )
    .await;

    // Nothing changed yet: a sync checks but changes nothing
    let run = sync::sync_now(&pool, &s.wc, "manual", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (run.status.as_str(), run.checked, run.changed),
        ("ok", 1, 0)
    );

    // Windchill revises the part (with a change notice)
    assert!(s.mock.change("FST-2002", "revise"));
    let run = sync::sync_now(&pool, &s.wc, "schedule", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(run.status, "ok");
    assert_eq!(run.changed, 1);
    assert_eq!(run.flagged_links, 1);
    assert_eq!(run.details["changed"][0]["number"], "FST-2002");

    let updated = get_item(&s.app, id(&build)).await;
    let link = &updated["links"]["windchill_part"];
    assert_eq!(link["is_suspect"], true);
    let change = &link["windchill_change"];
    assert_eq!(change["number"], "FST-2002");
    assert_eq!(change["changes"]["wc_revision"]["to"], "B.1");
    assert_eq!(change["changes"]["state"]["to"], "In Work");
    assert_eq!(updated["lookups"]["windchill_part_revision"], "B.1");

    let mirror = get_item(&s.app, hit["item_id"].as_str().unwrap()).await;
    assert!(mirror["properties"]["change_notice"]
        .as_str()
        .unwrap()
        .starts_with("CN-"));

    // Audit: the sync's field changes on the Windchill record, MARK_SUSPECT on the build
    let audit = get(
        &s.app,
        &format!("/api/items/{}/audit", hit["item_id"].as_str().unwrap()),
    )
    .await;
    let sync_rows: Vec<&Value> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["action"] == "UPDATE_FIELD")
        .collect();
    assert!(sync_rows
        .iter()
        .all(|a| a["changed_by"] == "Windchill sync"));
    assert!(sync_rows.iter().any(|a| a["field_key"] == "wc_revision"));
    let audit = get(&s.app, &format!("/api/items/{}/audit", id(&build))).await;
    let mark = audit
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["action"] == "MARK_SUSPECT")
        .expect("MARK_SUSPECT row");
    assert_eq!(mark["new_value"]["reason"], "windchill_changed");
    assert_eq!(mark["link_target"], "FST-2002 Rev A");

    // Jordan gets a suspect notification
    let (_, notes) = send(
        &s.app,
        Method::GET,
        "/api/notifications",
        Some(JORDAN),
        None,
    )
    .await;
    let note = &notes["notifications"][0];
    assert_eq!(note["kind"], "suspect");
    assert!(note["body"]
        .as_str()
        .unwrap()
        .contains("Windchill part FST-2002 changed"));

    // Release is blocked until the engineer reviews the change
    let (status, _) = post(&s.app, &build["id"], "submit", JORDAN, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let link_id = link["link_id"].as_str().unwrap();
    let (status, _) = send(
        &s.app,
        Method::POST,
        &format!("/api/links/{link_id}/clear-suspect"),
        Some(JORDAN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let cleared = get_item(&s.app, id(&build)).await;
    assert_eq!(cleared["links"]["windchill_part"]["is_suspect"], false);
    assert!(cleared["links"]["windchill_part"]["windchill_change"].is_null());

    // A new iteration changes the revision text but the sync flags it again;
    // a name-only change would not
    assert!(s.mock.change("FST-2002", "iterate"));
    let run = sync::sync_now(&pool, &s.wc, "manual", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(run.flagged_links, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_sync_records_missing_and_failures(pool: PgPool) {
    let s = setup(pool.clone()).await;
    resolve(&s.app, "SEA-3001").await;
    resolve(&s.app, "SEA-3002").await;

    s.mock.remove("SEA-3002");
    let run = sync::sync_now(&pool, &s.wc, "manual", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (run.status.as_str(), run.checked, run.missing),
        ("ok", 2, 1)
    );
    assert_eq!(run.details["missing"][0]["number"], "SEA-3002");

    // Wrong password: the run fails at once with a message people can act on
    let url = s.wc.config.base_url.to_string();
    let bad = client(&url, "wrong");
    let run = sync::sync_now(&pool, &bad, "manual", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(run.status, "failed");
    assert!(run.message.as_deref().unwrap().contains("WINDCHILL_USER"));
    assert!(!run.message.as_deref().unwrap().contains("wrong"));

    // Unreachable Windchill: 502 with a clear code, never a 500
    let down = client("http://127.0.0.1:9/Windchill", PASSWORD);
    let app = build_router_with(pool.clone(), AuthMode::Demo, WindchillState(Some(down)));
    let (status, body) = resolve(&app, "SEA-3001").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{}", body);
    assert_eq!(body["error"]["code"], "WINDCHILL_UNAVAILABLE");

    // Status reports the latest runs
    let status = get(&s.app, "/api/windchill/status").await;
    assert_eq!(status["enabled"], true);
    assert_eq!(status["last_run"]["status"], "failed");
    assert_eq!(status["recent_runs"].as_array().unwrap().len(), 2);
    assert_eq!(status["tables"][0]["slug"], "windchill-parts");
    assert_eq!(status["tables"][0]["record_count"], 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_one_sync_at_a_time(pool: PgPool) {
    let s = setup(pool.clone()).await;
    let first = sync::start_run(&pool, "manual", None).await.unwrap();
    assert!(first.is_some());
    let (status, body) = send(&s.app, Method::POST, "/api/windchill/sync", Some(SAM), None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
    sync::execute_run(&pool, &s.wc, first.unwrap()).await;

    let (status, body) = send(&s.app, Method::POST, "/api/windchill/sync", Some(SAM), None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{}", body);
    let run_id = body["run_id"].as_str().unwrap().to_string();
    for _ in 0..50 {
        let run = get(&s.app, &format!("/api/windchill/runs/{run_id}")).await;
        if run["status"] != "running" {
            assert_eq!(run["status"], "ok");
            assert_eq!(run["started_by"], "Sam Lee");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("sync did not finish");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_import_matches_windchill_numbers(pool: PgPool) {
    let s = setup(pool).await;
    builds_with_windchill_column(&s.app).await;
    let csv = "Name,Windchill part\nSkid A,PIP-5001\nSkid B,NOT-THERE\n";
    let options = json!({
        "id_column": null,
        "mapping": { "Name": "name", "Windchill part": "windchill_part" },
        "update_existing": false
    });
    let boundary = "XBOUNDARY";
    let body = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"b.csv\"\r\nContent-Type: text/csv\r\n\r\n{csv}\r\n--{b}\r\nContent-Disposition: form-data; name=\"options\"\r\n\r\n{options}\r\n--{b}--\r\n",
        b = boundary
    );
    let req = axum::http::Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/builds/import?dry_run=false")
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(axum::body::Body::from(body))
        .unwrap();
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let res = s.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let result: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(result["summary"]["ok"], 1, "{}", result);
    assert_eq!(result["summary"]["error"], 1, "{}", result);

    let items = get(&s.app, "/api/item-types/builds/items").await;
    assert_eq!(
        items[0]["links"]["windchill_part"]["target_item_code"],
        "PIP-5001"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_windchill_off(pool: PgPool) {
    let app = build_router(pool);
    let status = get(&app, "/api/windchill/status").await;
    assert_eq!(status["enabled"], false);
    assert!(status["tables"].as_array().unwrap().is_empty());
    let (code, body) = resolve(&app, "BRK-1001").await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert!(body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("WINDCHILL_URL"));
    let (code, _) = send(&app, Method::POST, "/api/windchill/sync", None, None).await;
    assert_eq!(code, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_seeded_demo_refers_to_windchill(pool: PgPool) {
    let (_mock, url) = start_mock().await;
    let wc = client(&url, PASSWORD);
    plm_api::seed::run_seeder_with(&pool, Some(wc.clone()))
        .await
        .unwrap();
    let app = build_router_with(pool.clone(), AuthMode::Demo, WindchillState(Some(wc)));
    let parts = get(&app, "/api/item-types/parts/items").await;
    let parts = parts.as_array().unwrap();
    let linked = parts
        .iter()
        .filter(|p| p["links"]["windchill_part"].is_object())
        .count();
    assert_eq!(linked, 55);
    let brk = parts.iter().find(|p| p["item_code"] == "BRK-1001").unwrap();
    assert_eq!(
        brk["lookups"]["windchill_part_latest_change_notice"],
        "CN-24001"
    );
    // Seeding twice does nothing (the Windchill tables don't count as demo data)
    plm_api::seed::run_seeder(&pool).await.unwrap();
    let again = get(&app, "/api/item-types/parts/items").await;
    assert_eq!(again.as_array().unwrap().len(), parts.len());
}
