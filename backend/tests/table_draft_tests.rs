//! Table design drafts: columns, column rules, formatting rules, owner and
//! approval flow change through a draft, are reviewed and published with
//! design audit rows.
mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::design::DesignPolicy;
use plm_api::{build_router, build_router_with_design};
use serde_json::{json, Value};
use sqlx::PgPool;

fn routers(pool: &PgPool) -> (axum::Router, axum::Router) {
    (
        build_router(pool.clone()),
        build_router_with_design(pool.clone(), DesignPolicy { approvals: true }),
    )
}

const T: &str = "/api/item-types/tests";

/// Tests table: Name, Result (choice), Notes (empty everywhere); 3 records.
async fn setup(direct: &axum::Router) -> Vec<Value> {
    create_type(
        direct,
        "Tests",
        "TST",
        json!([
            { "name": "Name", "data_type": "text" },
            { "name": "Result", "data_type": "enum", "config": { "options": ["Pass", "Fail"] } },
            { "name": "Notes", "data_type": "text" }
        ]),
    )
    .await;
    let mut items = Vec::new();
    for (name, result) in [("Burst", "Fail"), ("Leak", "Fail"), ("Flow", "Pass")] {
        items.push(
            create_item(
                direct,
                "tests",
                None,
                json!({ "properties": { "name": name, "result": result } }),
            )
            .await,
        );
    }
    items
}

async fn call(
    app: &axum::Router,
    method: Method,
    uri: &str,
    actor: &str,
    body: Option<Value>,
) -> Value {
    let (status, out) = send(app, method, uri, Some(actor), body).await;
    assert_eq!(status, StatusCode::OK, "{} -> {}", uri, out);
    out
}

async fn open_draft(app: &axum::Router, actor: &str) -> String {
    let out = call(app, Method::POST, &format!("{}/draft", T), actor, None).await;
    out["id"].as_str().unwrap().to_string()
}

fn field_keys(table: &Value) -> Vec<String> {
    table["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["key"].as_str().unwrap().to_string())
        .collect()
}

fn field_id(table: &Value, key: &str) -> String {
    table["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == key)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[sqlx::test(migrations = "./migrations")]
async fn field_add_goes_to_draft(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let rig = json!({ "name": "Rig", "data_type": "text" });

    // A live change is refused
    let (status, body) = send(
        &app,
        Method::POST,
        &format!("{}/fields", T),
        Some(SAM),
        Some(rig.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
    assert_eq!(body["error"]["code"], "DRAFT_REQUIRED");

    let draft = open_draft(&app, SAM).await;
    let field = call(
        &app,
        Method::POST,
        &format!("{}/fields?draft={}", T, draft),
        SAM,
        Some(rig),
    )
    .await;
    assert_eq!(field["key"], "rig");
    let rig_id = field["id"].as_str().unwrap().to_string();

    // Live is untouched and says who is editing; the draft shows the column
    let live = get(&app, T).await;
    assert_eq!(field_keys(&live), vec!["name", "result", "notes"]);
    assert_eq!(live["open_draft"]["author"], "Sam Lee");
    let in_draft = get(&app, &format!("{}?draft={}", T, draft)).await;
    assert_eq!(
        field_keys(&in_draft),
        vec!["name", "result", "notes", "rig"]
    );
    assert_eq!(field_id(&in_draft, "rig"), rig_id);
    assert_eq!(in_draft["draft"]["changes"], 1);

    // The new column keeps its id, so later edits in the draft can name it
    let changed = call(
        &app,
        Method::PATCH,
        &format!("{}/fields/{}?draft={}", T, rig_id, draft),
        SAM,
        Some(json!({ "is_required": true })),
    )
    .await;
    assert_eq!(changed["is_required"], true);
    assert_eq!(changed["violations"], 3);

    let detail = get(&app, &format!("/api/design-drafts/{}", draft)).await;
    let changes = detail["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1, "{:?}", changes);
    assert_eq!(changes[0]["element"], "field");
    assert_eq!(changes[0]["action"], "add");
    assert_eq!(changes[0]["after"]["summary"], "Text · required");

    // Someone else can't write to Sam's draft
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("{}/fields/{}?draft={}", T, rig_id, draft),
        Some(JORDAN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn format_rules_in_draft(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let draft = open_draft(&app, SAM).await;
    call(
        &app,
        Method::POST,
        &format!("{}/fields?draft={}", T, draft),
        SAM,
        Some(json!({ "name": "Rig", "data_type": "text" })),
    )
    .await;
    // A rule on a column that exists only in the draft is accepted
    let rules = json!({ "rules": [
        { "field_key": "rig", "operator": "contains", "value": "A", "color": "amber" }
    ] });
    let out = call(
        &app,
        Method::PUT,
        &format!("{}/format-rules?draft={}", T, draft),
        SAM,
        Some(rules),
    )
    .await;
    assert_eq!(out["rules"].as_array().unwrap().len(), 1);

    let live = get(&app, &format!("{}/format-rules", T)).await;
    assert_eq!(live["rules"], json!([]));
    let drafted = get(&app, &format!("{}/format-rules?draft={}", T, draft)).await;
    assert_eq!(drafted["rules"][0]["field_key"], "rig");

    // A bad rule is refused like a live one
    let (status, body) = send(
        &app,
        Method::PUT,
        &format!("{}/format-rules?draft={}", T, draft),
        Some(SAM),
        Some(json!({ "rules": [{ "field_key": "nope", "operator": "blank", "color": "red" }] })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    // ...and the draft keeps only the good edits
    let detail = get(&app, &format!("/api/design-drafts/{}", draft)).await;
    let elements: Vec<&str> = detail["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["element"].as_str().unwrap())
        .collect();
    assert_eq!(elements, vec!["field", "format_rules"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn table_publish_applies_all(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let live = get(&app, T).await;
    let result_id = field_id(&live, "result");
    let notes_id = field_id(&live, "notes");

    let draft = open_draft(&app, SAM).await;
    let d = |path: &str| format!("{}{}?draft={}", T, path, draft);
    call(
        &app,
        Method::POST,
        &d("/fields"),
        SAM,
        Some(json!({ "name": "Rig", "data_type": "text" })),
    )
    .await;
    call(
        &app,
        Method::PATCH,
        &d(&format!("/fields/{}", result_id)),
        SAM,
        Some(json!({ "is_required": true })),
    )
    .await;
    let (status, _) = send(
        &app,
        Method::DELETE,
        &d(&format!("/fields/{}", notes_id)),
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    call(
        &app,
        Method::PUT,
        &d("/format-rules"),
        SAM,
        Some(json!({ "rules": [{ "field_key": "result", "operator": "eq", "value": "Fail", "color": "red" }] })),
    )
    .await;
    let owner = call(
        &app,
        Method::PUT,
        &d("/owner"),
        SAM,
        Some(json!({ "owner": { "kind": "user", "id": PRIYA } })),
    )
    .await;
    assert_eq!(owner["owner"]["name"], "Priya Shah");
    // Live owner unchanged until publish
    let live_owner = get(&app, &format!("{}/owner", T)).await;
    assert!(live_owner["owner"].is_null());

    let detail = call(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/submit", draft),
        SAM,
        Some(json!({ "note": "Tidy up the tests table" })),
    )
    .await;
    assert_eq!(detail["draft"]["state"], "in_review");
    assert_eq!(detail["target"]["kind"], "table");
    let detail = call(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        PRIYA,
        None,
    )
    .await;
    assert_eq!(detail["draft"]["state"], "published");

    let live = get(&app, T).await;
    assert_eq!(field_keys(&live), vec!["name", "result", "rig"]);
    assert!(live["open_draft"].is_null());
    let result = live["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "result")
        .unwrap();
    assert_eq!(result["is_required"], true);
    assert_eq!(live["owner_user_id"], PRIYA);
    let rules = get(&app, &format!("{}/format-rules", T)).await;
    assert_eq!(rules["rules"][0]["value"], "Fail");

    let audit = get(&app, "/api/design-audit?item_type=tests").await;
    let mut rows: Vec<(String, String, String, String)> = audit
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["element"].as_str().unwrap().to_string(),
                r["action"].as_str().unwrap().to_string(),
                r["proposed_by"].as_str().unwrap().to_string(),
                r["approved_by"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    rows.sort();
    let row = |e: &str, a: &str| (e.into(), a.into(), "Sam Lee".into(), "Priya Shah".into());
    assert_eq!(
        rows,
        vec![
            row("field", "add"),
            row("field", "change"),
            row("field", "remove"),
            row("format_rules", "change"),
            row("owner", "change"),
        ]
    );
    // The usual outbox events still fire, by the author
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM outbox_events WHERE event_type IN ('FIELD_ADDED','FIELD_UPDATED','FIELD_REMOVED','FORMAT_RULES_CHANGED','TABLE_OWNER_CHANGED')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(events >= 5, "{}", events);
}

#[sqlx::test(migrations = "./migrations")]
async fn draft_delete_of_used_field_refused_at_publish(pool: PgPool) {
    let (direct, app) = routers(&pool);
    let items = setup(&direct).await;
    let live = get(&app, T).await;
    let notes_id = field_id(&live, "notes");

    let draft = open_draft(&app, SAM).await;
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("{}/fields/{}?draft={}", T, notes_id, draft),
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    call(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/submit", draft),
        SAM,
        None,
    )
    .await;

    // Meanwhile someone writes a note on a record
    let (status, body) = patch_item(
        &direct,
        &items[0],
        json!({ "properties": { "notes": "Retest after rework" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);

    // The review shows the problem; approving is refused and changes nothing
    let detail = get(&app, &format!("/api/design-drafts/{}", draft)).await;
    assert_eq!(detail["changes"][0]["element"], "problem");
    let (status, body) = send(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        Some(PRIYA),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
    assert!(body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("some records have values"));
    let live = get(&app, T).await;
    assert_eq!(field_keys(&live), vec!["name", "result", "notes"]);
    let detail = get(&app, &format!("/api/design-drafts/{}", draft)).await;
    assert_eq!(detail["draft"]["state"], "in_review");

    // It can still be rejected back to Sam
    call(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/reject", draft),
        PRIYA,
        Some(json!({ "comment": "Notes are in use now" })),
    )
    .await;
}

#[sqlx::test(migrations = "./migrations")]
async fn table_flow_change_approved_by_current_flow(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    // Today Alex alone approves this table
    call(
        &direct,
        Method::PUT,
        &format!("{}/approval-flow", T),
        PRIYA,
        Some(json!({ "steps": [{ "name": "Quality", "approver_ids": [ALEX] }] })),
    )
    .await;

    // Engineers can't propose a flow change
    let draft_sam = open_draft(&app, SAM).await;
    let (status, _) = send(
        &app,
        Method::PUT,
        &format!("{}/approval-flow?draft={}", T, draft_sam),
        Some(SAM),
        Some(json!({ "steps": [] })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    call(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/discard", draft_sam),
        SAM,
        None,
    )
    .await;

    // Priya proposes Jordan instead
    let draft = open_draft(&app, PRIYA).await;
    let flow = call(
        &app,
        Method::PUT,
        &format!("{}/approval-flow?draft={}", T, draft),
        PRIYA,
        Some(json!({ "steps": [{ "name": "Manufacturing", "approver_ids": [JORDAN] }] })),
    )
    .await;
    assert_eq!(flow["steps"][0]["name"], "Manufacturing");
    let live_flow = get(&app, &format!("{}/approval-flow", T)).await;
    assert_eq!(live_flow["steps"][0]["name"], "Quality");

    call(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/submit", draft),
        PRIYA,
        None,
    )
    .await;
    // Decided by the flow in force now: Alex, not Jordan
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        Some(JORDAN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let detail = call(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        ALEX,
        None,
    )
    .await;
    assert_eq!(detail["draft"]["state"], "published");
    let live_flow = get(&app, &format!("{}/approval-flow", T)).await;
    assert_eq!(live_flow["steps"][0]["name"], "Manufacturing");
    assert_eq!(live_flow["updated_by"], "Priya Shah");
}
