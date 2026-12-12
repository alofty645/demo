mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

async fn as_user(app: &axum::Router, method: Method, uri: &str, actor: &str) -> Value {
    let (status, body) = send(app, method, uri, Some(actor), None).await;
    assert!(status.is_success(), "{} -> {}", uri, body);
    body
}

async fn set_flow(app: &axum::Router, actor: &str, steps: Value) -> (StatusCode, Value) {
    send(
        app,
        Method::PUT,
        "/api/item-types/parts/approval-flow",
        Some(actor),
        Some(json!({ "steps": steps })),
    )
    .await
}

fn two_step() -> Value {
    json!([
        { "name": "Engineering review", "rule": "any", "approver_ids": [PRIYA] },
        { "name": "Quality sign-off", "rule": "any", "approver_ids": [ALEX] }
    ])
}

async fn notifications(app: &axum::Router, actor: &str) -> Value {
    as_user(app, Method::GET, "/api/notifications", actor).await
}

fn kinds(list: &Value) -> Vec<String> {
    list["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["kind"].as_str().unwrap().to_string())
        .collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn test_default_flow_reported(pool: PgPool) {
    let app = build_router(pool);
    parts_with_bolt(&app).await;
    let flow = get(&app, "/api/item-types/parts/approval-flow").await;
    assert_eq!(flow["is_default"], true);
    assert_eq!(flow["steps"].as_array().unwrap().len(), 1);
    // Anyone with the Approver role: Alex and Priya
    assert_eq!(flow["steps"][0]["approvers"].as_array().unwrap().len(), 2);
    let all = get(&app, "/api/approval-flows").await;
    assert_eq!(all.as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_only_approvers_edit_flows_and_rules_are_checked(pool: PgPool) {
    let app = build_router(pool);
    parts_with_bolt(&app).await;

    let (status, _) = set_flow(&app, SAM, two_step()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, err) = set_flow(
        &app,
        PRIYA,
        json!([
            { "name": " ", "rule": "any" },
            { "name": "Sign-off", "rule": "all", "approver_ids": [ALEX] },
            { "name": "sign-off", "rule": "maybe" }
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", err);
    let details = &err["error"]["details"];
    assert!(details["steps.0.name"].is_string());
    assert!(details["steps.1.rule"].is_string());
    assert!(details["steps.2.name"].is_string());
    assert!(details["steps.2.rule"].is_string());

    let (status, flow) = set_flow(&app, PRIYA, two_step()).await;
    assert_eq!(status, StatusCode::OK, "{}", flow);
    assert_eq!(flow["is_default"], false);
    assert_eq!(flow["updated_by"], "Priya Shah");
    assert_eq!(flow["steps"][1]["approvers"][0]["name"], "Alex Chen");

    // No steps: back to the default
    let (status, flow) = set_flow(&app, PRIYA, json!([])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(flow["is_default"], true);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_two_step_flow_runs_in_order_with_notifications(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    set_flow(&app, PRIYA, two_step()).await;

    let (status, _) = post(
        &app,
        &bolt["id"],
        "submit",
        SAM,
        Some(json!({ "note": "Ready" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Step 1 is Priya's: Alex is refused, and only Priya was told
    let (status, err) = post(&app, &bolt["id"], "approve", ALEX, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(err["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Priya Shah"));
    assert_eq!(
        kinds(&notifications(&app, PRIYA).await),
        ["approval_waiting"]
    );
    assert_eq!(notifications(&app, ALEX).await["unread_count"], 0);

    let inbox = as_user(&app, Method::GET, "/api/approvals", PRIYA).await;
    assert_eq!(inbox[0]["step_number"], 1);
    assert_eq!(inbox[0]["step_count"], 2);
    assert_eq!(inbox[0]["can_decide"], true);
    let inbox = as_user(&app, Method::GET, "/api/approvals", ALEX).await;
    assert_eq!(inbox[0]["can_decide"], false);
    assert_eq!(inbox[0]["waiting_on"], json!(["Priya Shah"]));

    let (status, item) = post(
        &app,
        &bolt["id"],
        "approve",
        PRIYA,
        Some(json!({ "comment": "Drawing checked" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", item);
    assert_eq!(item["lifecycle_state"], "InReview");

    // Now Alex's turn; Priya can't approve twice
    let (status, _) = post(&app, &bolt["id"], "approve", PRIYA, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        kinds(&notifications(&app, ALEX).await),
        ["approval_waiting"]
    );
    assert_eq!(
        kinds(&notifications(&app, SAM).await),
        ["approval_progress"]
    );

    let approval = as_user(
        &app,
        Method::GET,
        &format!("/api/items/{}/approval", bolt["id"].as_str().unwrap()),
        ALEX,
    )
    .await;
    assert_eq!(approval["can_decide"], true);
    let steps = &approval["requests"][0]["steps"];
    assert_eq!(steps[0]["status"], "approved");
    assert_eq!(steps[0]["decisions"][0]["comment"], "Drawing checked");
    assert_eq!(steps[1]["status"], "current");

    let (status, item) = post(&app, &bolt["id"], "approve", ALEX, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(item["lifecycle_state"], "Released");
    assert_eq!(
        kinds(&notifications(&app, SAM).await),
        ["approved", "approval_progress"]
    );

    let audit = get(
        &app,
        &format!("/api/items/{}/audit", bolt["id"].as_str().unwrap()),
    )
    .await;
    let actions: Vec<&str> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["action"].as_str())
        .collect();
    assert_eq!(actions, vec!["CREATE", "SUBMIT", "APPROVE_STEP", "APPROVE"]);
    assert_eq!(audit[2]["comment"], "Drawing checked");

    // Reading notifications
    let list = notifications(&app, SAM).await;
    assert_eq!(list["unread_count"], 2);
    let first = list["notifications"][0]["id"].as_str().unwrap().to_string();
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/notifications/{}/read", first),
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // Someone else's notification is not found
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/notifications/{}/read", first),
        Some(ALEX),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(notifications(&app, SAM).await["unread_count"], 1);
    as_user(&app, Method::POST, "/api/notifications/read-all", SAM).await;
    assert_eq!(notifications(&app, SAM).await["unread_count"], 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_all_of_step_needs_everyone_and_skips_submitter(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    set_flow(
        &app,
        PRIYA,
        json!([{ "name": "Board", "rule": "all", "approver_ids": [PRIYA, ALEX, JORDAN] }]),
    )
    .await;

    // Jordan submits: Priya and Alex must both approve
    post(&app, &bolt["id"], "submit", JORDAN, None).await;
    let (_, item) = post(&app, &bolt["id"], "approve", PRIYA, None).await;
    assert_eq!(item["lifecycle_state"], "InReview");
    let inbox = get(&app, "/api/approvals").await;
    assert_eq!(inbox[0]["waiting_on"], json!(["Alex Chen"]));
    let (_, item) = post(&app, &bolt["id"], "approve", ALEX, None).await;
    assert_eq!(item["lifecycle_state"], "Released");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_named_engineer_can_approve_and_reject_ends_request(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    set_flow(
        &app,
        PRIYA,
        json!([{ "name": "Manufacturing check", "approver_ids": [JORDAN] }, { "name": "Release" }]),
    )
    .await;
    post(&app, &bolt["id"], "submit", SAM, None).await;

    // Jordan is an Engineer but named on step 1
    let (status, item) = post(&app, &bolt["id"], "approve", JORDAN, None).await;
    assert_eq!(status, StatusCode::OK, "{}", item);

    let (status, item) = post(
        &app,
        &bolt["id"],
        "reject",
        ALEX,
        Some(json!({ "comment": "Torque missing" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(item["lifecycle_state"], "Draft");
    let sam = notifications(&app, SAM).await;
    assert_eq!(sam["notifications"][0]["kind"], "rejected");
    assert!(sam["notifications"][0]["body"]
        .as_str()
        .unwrap()
        .contains("Torque missing"));

    let approval = get(
        &app,
        &format!("/api/items/{}/approval", bolt["id"].as_str().unwrap()),
    )
    .await;
    let request = &approval["requests"][0];
    assert_eq!(request["status"], "rejected");
    assert_eq!(request["steps"][0]["status"], "approved");
    assert_eq!(request["steps"][1]["status"], "rejected");
    assert_eq!(approval["can_decide"], false);

    // Resubmitting opens a new request from step 1
    post(&app, &bolt["id"], "submit", SAM, None).await;
    let approval = get(
        &app,
        &format!("/api/items/{}/approval", bolt["id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(approval["requests"].as_array().unwrap().len(), 2);
    assert_eq!(approval["requests"][0]["status"], "pending");
    assert_eq!(approval["requests"][0]["current_step"], 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_submit_refused_when_only_submitter_could_approve(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    set_flow(
        &app,
        PRIYA,
        json!([{ "name": "Manager", "approver_ids": [PRIYA] }]),
    )
    .await;
    let (status, err) = post(&app, &bolt["id"], "submit", PRIYA, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", err);
    assert!(err["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Manager"));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_flow_change_does_not_affect_request_in_progress(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    post(&app, &bolt["id"], "submit", SAM, None).await;
    set_flow(&app, PRIYA, two_step()).await;
    // Still the default single step: Alex can release it
    let (_, item) = post(&app, &bolt["id"], "approve", ALEX, None).await;
    assert_eq!(item["lifecycle_state"], "Released");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_approval_diff_against_previous_revision(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    let id = bolt["id"].as_str().unwrap();

    // First revision: every filled column is new
    let approval = get(&app, &format!("/api/items/{}/approval", id)).await;
    assert!(approval["diff"]["against"].is_null());
    assert_eq!(approval["diff"]["changes"][0]["after"], "Bolt");

    post(&app, &bolt["id"], "submit", SAM, None).await;
    post(&app, &bolt["id"], "approve", PRIYA, None).await;
    let (_, rev_b) = post(&app, &bolt["id"], "revise", SAM, None).await;
    let (status, rev_b) =
        patch_item(&app, &rev_b, json!({ "properties": { "name": "Bolt M8" } })).await;
    assert_eq!(status, StatusCode::OK);
    let approval = get(
        &app,
        &format!("/api/items/{}/approval", rev_b["id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(approval["diff"]["against"]["revision"], "A");
    assert_eq!(approval["diff"]["changes"][0]["before"], "Bolt");
    assert_eq!(approval["diff"]["changes"][0]["after"], "Bolt M8");
    assert_eq!(approval["diff"]["column_count"], 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_revise_notifies_owner_of_suspect_link(pool: PgPool) {
    let app = build_router(pool);
    let parts = create_type(
        &app,
        "Parts",
        "PRT",
        json!([{ "name": "Name", "data_type": "text" }]),
    )
    .await;
    create_type(
        &app,
        "Assemblies",
        "ASM",
        json!([{ "name": "Name", "data_type": "text" },
               { "name": "Part", "data_type": "record_link", "config": { "target_item_type_id": parts["id"] } }]),
    )
    .await;
    let bolt = create_item(
        &app,
        "parts",
        Some(SAM),
        json!({ "properties": { "name": "Bolt" } }),
    )
    .await;
    post(&app, &bolt["id"], "submit", SAM, None).await;
    post(&app, &bolt["id"], "approve", PRIYA, None).await;
    let asm = create_item(
        &app,
        "assemblies",
        Some(SAM),
        json!({ "properties": { "name": "Frame" }, "links": { "part": bolt["id"] } }),
    )
    .await;

    post(&app, &bolt["id"], "revise", JORDAN, None).await;
    let list = notifications(&app, SAM).await;
    let suspect = list["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "suspect")
        .expect("suspect notification");
    assert_eq!(suspect["item_id"], asm["id"]);
    assert_eq!(suspect["type_slug"], "assemblies");
    assert_eq!(suspect["actor_name"], "Jordan Taylor");
}
