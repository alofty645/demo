//! Design drafts for dashboards: open, edit, submit, approve/reject, publish,
//! design audit.
mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::design::DesignPolicy;
use plm_api::{build_router, build_router_with_design};
use serde_json::{json, Value};
use sqlx::PgPool;

/// Routers over one database: `setup` writes directly (approvals off), `app`
/// enforces drafts.
fn routers(pool: &PgPool) -> (axum::Router, axum::Router) {
    (
        build_router(pool.clone()),
        build_router_with_design(pool.clone(), DesignPolicy { approvals: true }),
    )
}

fn bar(title: &str) -> Value {
    json!({ "title": title, "kind": "bar", "config": { "group_by": "result", "measure": "count" } })
}

fn note(title: &str) -> Value {
    json!({
        "title": title,
        "kind": "note",
        "config": {
            "text": "{failed} tests failed.",
            "values": [{ "name": "failed", "table": "tests", "measure": "count",
                         "filters": [{ "column": "result", "values": ["Fail"] }] }]
        }
    })
}

/// Tests table (3 records) with two live charts on its Dashboard tab.
async fn setup(direct: &axum::Router) -> Vec<String> {
    create_type(
        direct,
        "Tests",
        "TST",
        json!([
            { "name": "Name", "data_type": "text" },
            { "name": "Result", "data_type": "enum", "config": { "options": ["Pass", "Fail"] } }
        ]),
    )
    .await;
    for (name, result) in [("Burst", "Fail"), ("Leak", "Fail"), ("Flow", "Pass")] {
        create_item(
            direct,
            "tests",
            None,
            json!({ "properties": { "name": name, "result": result } }),
        )
        .await;
    }
    let mut ids = Vec::new();
    for title in ["By result", "Results again"] {
        let chart = post_ok(direct, "/api/item-types/tests/dashboard/charts", bar(title)).await;
        ids.push(id(&chart).to_string());
    }
    ids
}

async fn open(app: &axum::Router, uri: &str, actor: &str) -> (StatusCode, Value) {
    send(app, Method::POST, uri, Some(actor), None).await
}

async fn open_ok(app: &axum::Router, uri: &str, actor: &str) -> String {
    let (status, body) = open(app, uri, actor).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    body["id"].as_str().unwrap().to_string()
}

async fn as_user(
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

fn titles(dashboard: &Value) -> Vec<String> {
    dashboard["charts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["title"].as_str().unwrap().to_string())
        .collect()
}

const TAB: &str = "/api/item-types/tests/dashboard";

#[sqlx::test(migrations = "./migrations")]
async fn opening_copies_live_charts(pool: PgPool) {
    let (direct, app) = routers(&pool);
    let live = setup(&direct).await;
    let draft = open_ok(&app, &format!("{}/draft", TAB), SAM).await;

    let view = get(&app, &format!("{}?draft={}", TAB, draft)).await;
    let sources: Vec<String> = view["charts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["source_chart_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(sources, live);
    assert_eq!(view["draft"]["changes"], 0);
    assert_eq!(view["draft"]["author"], "Sam Lee");

    // Opening again resumes the same draft; someone else is refused
    assert_eq!(open_ok(&app, &format!("{}/draft", TAB), SAM).await, draft);
    let (status, body) = open(&app, &format!("{}/draft", TAB), JORDAN).await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
    assert_eq!(body["error"]["code"], "DRAFT_OPEN");
    assert_eq!(body["error"]["details"]["author"], "Sam Lee");

    // The live view says who is editing
    let live_view = get(&app, TAB).await;
    assert_eq!(live_view["open_draft"]["author"], "Sam Lee");
    assert!(live_view.get("draft").is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn chart_writes_need_a_draft(pool: PgPool) {
    let (direct, app) = routers(&pool);
    let live = setup(&direct).await;
    let (status, body) = send(
        &app,
        Method::POST,
        &format!("{}/charts", TAB),
        Some(SAM),
        Some(bar("New")),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
    assert_eq!(body["error"]["code"], "DRAFT_REQUIRED");
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("{}/charts/{}", TAB, live[0]),
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Someone else's draft can't be written to
    let draft = open_ok(&app, &format!("{}/draft", TAB), SAM).await;
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("{}/charts?draft={}", TAB, draft),
        Some(JORDAN),
        Some(bar("New")),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Shared dashboards too
    let dash = post_ok(&app, "/api/dashboards", json!({ "name": "Programme" })).await;
    let (status, body) = send(
        &app,
        Method::POST,
        &format!("/api/dashboards/{}/charts", id(&dash)),
        Some(SAM),
        Some(json!({ "table": "tests", "title": "X", "kind": "kpi", "config": { "measure": "count" } })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
    assert_eq!(body["error"]["code"], "DRAFT_REQUIRED");
}

#[sqlx::test(migrations = "./migrations")]
async fn draft_edits_dont_touch_live(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let draft = open_ok(&app, &format!("{}/draft", TAB), SAM).await;
    let view = get(&app, &format!("{}?draft={}", TAB, draft)).await;
    let first = view["charts"][0]["id"].as_str().unwrap().to_string();
    let second = view["charts"][1]["id"].as_str().unwrap().to_string();

    as_user(
        &app,
        Method::PATCH,
        &format!("{}/charts/{}?draft={}", TAB, first, draft),
        SAM,
        Some(bar("Renamed")),
    )
    .await;
    as_user(
        &app,
        Method::DELETE,
        &format!("{}/charts/{}?draft={}", TAB, second, draft),
        SAM,
        None,
    )
    .await;
    as_user(
        &app,
        Method::POST,
        &format!("{}/charts?draft={}", TAB, draft),
        SAM,
        Some(note("Status")),
    )
    .await;

    let live = get(&app, TAB).await;
    assert_eq!(titles(&live), vec!["By result", "Results again"]);
    let drafted = get(&app, &format!("{}?draft={}", TAB, draft)).await;
    assert_eq!(titles(&drafted), vec!["Renamed", "Status"]);
    assert_eq!(drafted["draft"]["changes"], 3);
    // The draft's note works its values out like a live one
    assert_eq!(
        drafted["charts"][1]["data"]["values"]["failed"]["value"],
        2.0
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn live_reads_ignore_draft_rows(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let dash = post_ok(&app, "/api/dashboards", json!({ "name": "Programme" })).await;
    let dash_id = id(&dash).to_string();
    let draft = open_ok(&app, &format!("/api/dashboards/{}/draft", dash_id), SAM).await;
    as_user(
        &app,
        Method::POST,
        &format!("/api/dashboards/{}/charts?draft={}", dash_id, draft),
        SAM,
        Some(json!({ "table": "tests", "title": "Count", "kind": "kpi", "config": { "measure": "count" } })),
    )
    .await;
    let live = get(&app, &format!("/api/dashboards/{}", dash_id)).await;
    assert_eq!(live["charts"].as_array().unwrap().len(), 0);
    assert_eq!(live["chart_count"], 0);
    let list = get(&app, "/api/dashboards").await;
    assert_eq!(list[0]["chart_count"], 0);
    assert_eq!(get(&app, TAB).await["charts"].as_array().unwrap().len(), 2);
    let drafted = get(
        &app,
        &format!("/api/dashboards/{}?draft={}", dash_id, draft),
    )
    .await;
    assert_eq!(titles(&drafted), vec!["Count"]);
}

/// Sam renames a chart and adds a note on the Tests tab, then submits.
async fn sam_submits(app: &axum::Router) -> String {
    let draft = open_ok(app, &format!("{}/draft", TAB), SAM).await;
    let view = get(app, &format!("{}?draft={}", TAB, draft)).await;
    let first = view["charts"][0]["id"].as_str().unwrap().to_string();
    as_user(
        app,
        Method::PATCH,
        &format!("{}/charts/{}?draft={}", TAB, first, draft),
        SAM,
        Some(bar("Results by outcome")),
    )
    .await;
    as_user(
        app,
        Method::POST,
        &format!("{}/charts?draft={}", TAB, draft),
        SAM,
        Some(note("Status")),
    )
    .await;
    let detail = as_user(
        app,
        Method::POST,
        &format!("/api/design-drafts/{}/submit", draft),
        SAM,
        Some(json!({ "note": "Clearer title plus a status line" })),
    )
    .await;
    assert_eq!(detail["draft"]["state"], "in_review");
    assert_eq!(detail["changes"].as_array().unwrap().len(), 2);
    draft
}

#[sqlx::test(migrations = "./migrations")]
async fn submit_approve_publishes(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let draft = sam_submits(&app).await;

    // In review: the author can't keep editing
    let (status, body) = send(
        &app,
        Method::POST,
        &format!("{}/charts?draft={}", TAB, draft),
        Some(SAM),
        Some(bar("More")),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "DRAFT_IN_REVIEW");

    let detail = as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        PRIYA,
        Some(json!({ "comment": "Looks good" })),
    )
    .await;
    assert_eq!(detail["draft"]["state"], "published");

    let live = get(&app, TAB).await;
    assert_eq!(
        titles(&live),
        vec!["Results by outcome", "Results again", "Status"]
    );
    assert!(live.get("open_draft").is_none());

    let audit: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT element, action, proposed_by, approved_by FROM design_audit ORDER BY element",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        audit,
        vec![
            (
                "chart".into(),
                "change".into(),
                "Sam Lee".into(),
                "Priya Shah".into()
            ),
            (
                "note".into(),
                "add".into(),
                "Sam Lee".into(),
                "Priya Shah".into()
            ),
        ]
    );
    // The note's words are kept as Sam's
    let note_id = live["charts"][2]["id"].as_str().unwrap();
    let versions = get(&app, &format!("/api/dashboard-notes/{}/versions", note_id)).await;
    assert_eq!(versions[0]["saved_by"], "Sam Lee");
    // No leftover draft rows
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM dashboard_charts WHERE draft_id IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rows, 0);
    // Sam hears it went live
    let (_, sam_bell) = send(&app, Method::GET, "/api/notifications", Some(SAM), None).await;
    assert_eq!(sam_bell["notifications"][0]["kind"], "approved");
    assert_eq!(sam_bell["notifications"][0]["draft_id"], draft.as_str());
}

#[sqlx::test(migrations = "./migrations")]
async fn author_cannot_approve(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let draft = open_ok(&app, &format!("{}/draft", TAB), PRIYA).await;
    as_user(
        &app,
        Method::POST,
        &format!("{}/charts?draft={}", TAB, draft),
        PRIYA,
        Some(bar("Hers")),
    )
    .await;
    as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/submit", draft),
        PRIYA,
        None,
    )
    .await;
    let (status, body) = send(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        Some(PRIYA),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{}", body);
    // An engineer can't decide the default flow either
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let detail = as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        ALEX,
        None,
    )
    .await;
    assert_eq!(detail["draft"]["state"], "published");
}

#[sqlx::test(migrations = "./migrations")]
async fn reject_returns_draft_to_author(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    // Two approvers must both approve, so one approval before the reject stays visible
    send(
        &direct,
        Method::PUT,
        "/api/item-types/tests/approval-flow",
        Some(PRIYA),
        Some(
            json!({ "steps": [{ "name": "Leads", "rule": "all", "approver_ids": [PRIYA, ALEX] }] }),
        ),
    )
    .await;
    let draft = sam_submits(&app).await;
    as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        PRIYA,
        None,
    )
    .await;
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/reject", draft),
        Some(ALEX),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let detail = as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/reject", draft),
        ALEX,
        Some(json!({ "comment": "Keep the old title" })),
    )
    .await;
    assert_eq!(detail["draft"]["state"], "draft");
    assert_eq!(detail["draft"]["reject_comment"], "Keep the old title");
    assert_eq!(detail["draft"]["rejected_by"], "Alex Chen");
    assert_eq!(
        titles(&get(&app, TAB).await),
        vec!["By result", "Results again"]
    );

    // Sam edits again and resubmits; Priya's earlier approval doesn't count
    as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/submit", draft),
        SAM,
        None,
    )
    .await;
    let detail = as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        ALEX,
        None,
    )
    .await;
    assert_eq!(detail["draft"]["state"], "in_review");
    assert_eq!(detail["waiting_on"], json!(["Priya Shah"]));
    let (_, bell) = send(&app, Method::GET, "/api/notifications", Some(SAM), None).await;
    let kinds: Vec<&str> = bell["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"rejected"), "{:?}", kinds);
}

#[sqlx::test(migrations = "./migrations")]
async fn publish_refuses_stale_base(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let draft = sam_submits(&app).await;
    // Something published in between (e.g. while approvals were switched off)
    sqlx::query(
        "UPDATE item_types SET dashboard_version = dashboard_version + 1 WHERE slug = 'tests'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let (status, body) = send(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        Some(PRIYA),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
    assert_eq!(body["error"]["code"], "DRAFT_STALE");
    assert_eq!(
        titles(&get(&app, TAB).await),
        vec!["By result", "Results again"]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn delete_dashboard_removes_draft(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let dash = post_ok(&app, "/api/dashboards", json!({ "name": "Programme" })).await;
    let dash_id = id(&dash).to_string();
    open_ok(&app, &format!("/api/dashboards/{}/draft", dash_id), JORDAN).await;
    // Jordan didn't make it, doesn't own it and isn't an approver
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/dashboards/{}", dash_id),
        Some(JORDAN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    as_user(
        &app,
        Method::DELETE,
        &format!("/api/dashboards/{}", dash_id),
        PRIYA,
        None,
    )
    .await;
    let drafts: i64 = sqlx::query_scalar("SELECT count(*) FROM design_drafts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(drafts, 0);
    let audit: (String, String, String) =
        sqlx::query_as("SELECT element, action, approved_by FROM design_audit")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        audit,
        ("dashboard".into(), "remove".into(), "Priya Shah".into())
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn shared_dashboard_flow_decides(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let dash = post_ok(&app, "/api/dashboards", json!({ "name": "Programme" })).await;
    let dash_id = id(&dash).to_string();

    // Sam proposes: Alex approves changes from now on, Priya owns it, new name
    let draft = open_ok(&app, &format!("/api/dashboards/{}/draft", dash_id), SAM).await;
    as_user(
        &app,
        Method::PUT,
        &format!("/api/dashboards/{}/approval-flow?draft={}", dash_id, draft),
        SAM,
        Some(json!({ "steps": [{ "name": "Quality", "approver_ids": [ALEX] }] })),
    )
    .await;
    as_user(
        &app,
        Method::PUT,
        &format!("/api/dashboards/{}/owner?draft={}", dash_id, draft),
        SAM,
        Some(json!({ "owner": { "kind": "user", "id": PRIYA } })),
    )
    .await;
    as_user(
        &app,
        Method::PATCH,
        &format!("/api/dashboards/{}?draft={}", dash_id, draft),
        SAM,
        Some(json!({ "name": "HX-200 programme" })),
    )
    .await;
    let detail = as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/submit", draft),
        SAM,
        None,
    )
    .await;
    let elements: Vec<&str> = detail["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["element"].as_str().unwrap())
        .collect();
    assert_eq!(elements, vec!["name", "owner", "flow"]);
    // Live is unchanged until approved; the flow in force now (any approver) decides
    assert_eq!(
        get(&app, &format!("/api/dashboards/{}", dash_id)).await["name"],
        "Programme"
    );
    as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        PRIYA,
        None,
    )
    .await;
    let live = get(&app, &format!("/api/dashboards/{}", dash_id)).await;
    assert_eq!(live["name"], "HX-200 programme");
    assert_eq!(live["owner"]["name"], "Priya Shah");
    let flow = get(&app, &format!("/api/dashboards/{}/approval-flow", dash_id)).await;
    assert_eq!(flow["is_default"], false);
    assert_eq!(flow["steps"][0]["approvers"][0]["name"], "Alex Chen");

    // Next change: only Alex decides
    let draft = open_ok(&app, &format!("/api/dashboards/{}/draft", dash_id), SAM).await;
    as_user(
        &app,
        Method::POST,
        &format!("/api/dashboards/{}/charts?draft={}", dash_id, draft),
        SAM,
        Some(json!({ "table": "tests", "title": "Count", "kind": "kpi", "config": { "measure": "count" } })),
    )
    .await;
    as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/submit", draft),
        SAM,
        None,
    )
    .await;
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        Some(PRIYA),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/approve", draft),
        ALEX,
        None,
    )
    .await;
    let live = get(&app, &format!("/api/dashboards/{}", dash_id)).await;
    assert_eq!(titles(&live), vec!["Count"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn my_work_lists_design_reviews(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let draft = sam_submits(&app).await;
    let priya = as_user(&app, Method::GET, "/api/my-work", PRIYA, None).await;
    assert_eq!(priya["counts"]["design_waiting"], 1);
    assert_eq!(priya["design_waiting"][0]["id"], draft.as_str());
    assert_eq!(priya["design_waiting"][0]["target"]["name"], "Tests");
    assert_eq!(priya["design_waiting"][0]["changes"], 2);
    let sam = as_user(&app, Method::GET, "/api/my-work", SAM, None).await;
    assert_eq!(sam["counts"]["design_waiting"], 0);
    let (_, bell) = send(&app, Method::GET, "/api/notifications", Some(PRIYA), None).await;
    assert_eq!(bell["notifications"][0]["kind"], "approval_waiting");
    assert_eq!(bell["notifications"][0]["draft_id"], draft.as_str());
    let mine = as_user(&app, Method::GET, "/api/design-drafts?mine=1", SAM, None).await;
    assert_eq!(mine.as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn draft_chart_with_removed_column_shows_problem(pool: PgPool) {
    let (direct, app) = routers(&pool);
    create_type(
        &direct,
        "Tests",
        "TST",
        json!([
            { "name": "Name", "data_type": "text" },
            { "name": "Result", "data_type": "enum", "config": { "options": ["Pass", "Fail"] } }
        ]),
    )
    .await;
    let draft = open_ok(&app, &format!("{}/draft", TAB), SAM).await;
    as_user(
        &app,
        Method::POST,
        &format!("{}/charts?draft={}", TAB, draft),
        SAM,
        Some(bar("By result")),
    )
    .await;
    let table = get(&app, "/api/item-types/tests").await;
    let field = table["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "result")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = send(
        &direct,
        Method::DELETE,
        &format!("/api/item-types/tests/fields/{}", field),
        None,
        None,
    )
    .await;
    assert!(status.is_success(), "{}", body);
    let drafted = get(&app, &format!("{}?draft={}", TAB, draft)).await;
    assert!(
        drafted["charts"][0]["data"]["problem"].is_string(),
        "{}",
        drafted
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn discard_throws_draft_away(pool: PgPool) {
    let (direct, app) = routers(&pool);
    setup(&direct).await;
    let draft = open_ok(&app, &format!("{}/draft", TAB), SAM).await;
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/submit", draft),
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "nothing changed yet");
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/discard", draft),
        Some(JORDAN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    as_user(
        &app,
        Method::POST,
        &format!("/api/design-drafts/{}/discard", draft),
        SAM,
        None,
    )
    .await;
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM dashboard_charts WHERE draft_id IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rows, 0);
    // Jordan can open one now
    open_ok(&app, &format!("{}/draft", TAB), JORDAN).await;
}
