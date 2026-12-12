mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrations = "./migrations")]
async fn test_submit_approve_releases(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;

    let (status, submitted) = post(
        &app,
        &bolt["id"],
        "submit",
        SAM,
        Some(json!({ "note": "Ready for build" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", submitted);
    assert_eq!(submitted["lifecycle_state"], "InReview");

    let (status, approved) = post(&app, &bolt["id"], "approve", PRIYA, None).await;
    assert_eq!(status, StatusCode::OK, "{}", approved);
    assert_eq!(approved["lifecycle_state"], "Released");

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
    assert_eq!(actions, vec!["CREATE", "SUBMIT", "APPROVE"]);
    let approve = &audit[2];
    assert_eq!(approve["changed_by"], "Priya Shah");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_reject_returns_to_draft_with_comment(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    post(&app, &bolt["id"], "submit", SAM, None).await;

    let (status, rejected) = post(
        &app,
        &bolt["id"],
        "reject",
        PRIYA,
        Some(json!({ "comment": "Torque spec missing" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", rejected);
    assert_eq!(rejected["lifecycle_state"], "Draft");

    // Editable again with the new updated_at
    let (status, _) = send(
        &app,
        Method::PATCH,
        &format!("/api/items/{}", bolt["id"].as_str().unwrap()),
        Some(SAM),
        Some(json!({ "properties": { "name": "Bolt M8" }, "expected_updated_at": rejected["updated_at"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let audit = get(
        &app,
        &format!("/api/items/{}/audit", bolt["id"].as_str().unwrap()),
    )
    .await;
    let reject = audit
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "REJECT")
        .unwrap();
    assert_eq!(reject["comment"], "Torque spec missing");
    assert_eq!(reject["changed_by_id"], PRIYA);

    let activity = get(&app, "/api/activity?action=REJECT").await;
    let entry = &activity["entries"][0];
    assert_eq!(entry["comment"], "Torque spec missing");
    assert_eq!(entry["user_name"], "Priya Shah");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_reject_requires_comment(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    post(&app, &bolt["id"], "submit", SAM, None).await;

    for body in [
        None,
        Some(json!({})),
        Some(json!({ "comment": "   " })),
        Some(json!(null)),
    ] {
        let (status, err) = post(&app, &bolt["id"], "reject", PRIYA, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", err);
        assert!(err["error"]["details"]["comment"].is_string());
    }
    let item = get(
        &app,
        &format!("/api/items/{}", bolt["id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(item["lifecycle_state"], "InReview");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_self_approval_forbidden(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    post(&app, &bolt["id"], "submit", PRIYA, None).await;

    let (status, err) = post(&app, &bolt["id"], "approve", PRIYA, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(err["error"]["code"], "FORBIDDEN");
    assert_eq!(
        err["error"]["message"],
        "You can't approve your own submission."
    );

    // A different approver can
    let (status, _) = post(&app, &bolt["id"], "approve", ALEX, None).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_engineer_cannot_approve(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    post(&app, &bolt["id"], "submit", SAM, None).await;

    for action in ["approve", "reject"] {
        let (status, err) = post(
            &app,
            &bolt["id"],
            action,
            JORDAN,
            Some(json!({ "comment": "no" })),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{}", action);
        assert_eq!(err["error"]["message"], "Only approvers can approve.");
    }
}

/// Zones table with zone ZN-001 released, Hazards table linking to it, and a
/// Draft hazard linked to the zone. Returns (zone, hazard).
async fn zone_and_hazard(app: &axum::Router) -> (serde_json::Value, serde_json::Value) {
    let zones = create_type(
        app,
        "Zones",
        "ZN",
        json!([{ "name": "Zone Name", "data_type": "text" }]),
    )
    .await;
    create_type(
        app,
        "Hazards",
        "HZ",
        json!([
            { "name": "Hazard Name", "data_type": "text" },
            { "name": "Zone", "data_type": "record_link", "config": { "target_item_type_id": zones["id"] } }
        ]),
    )
    .await;
    let zone = create_item(
        app,
        "zones",
        Some(SAM),
        json!({ "properties": { "zone_name": "Alpha" } }),
    )
    .await;
    post(app, &zone["id"], "submit", SAM, None).await;
    let (status, _) = post(app, &zone["id"], "approve", PRIYA, None).await;
    assert_eq!(status, StatusCode::OK);
    let hazard = create_item(
        app,
        "hazards",
        Some(SAM),
        json!({ "properties": { "hazard_name": "Pinch" }, "links": { "zone": zone["id"] } }),
    )
    .await;
    (zone, hazard)
}

#[sqlx::test(migrations = "./migrations")]
async fn test_submit_blocked_by_suspect_links(pool: PgPool) {
    let app = build_router(pool);
    let (zone, hazard) = zone_and_hazard(&app).await;

    // Revising the zone flags the hazard's link suspect
    let (status, _) = post(&app, &zone["id"], "revise", SAM, None).await;
    assert_eq!(status, StatusCode::OK);

    let (status, err) = post(&app, &hazard["id"], "submit", SAM, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(err["error"]["message"]
        .as_str()
        .unwrap()
        .contains("suspect"));
    let item = get(
        &app,
        &format!("/api/items/{}", hazard["id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(item["lifecycle_state"], "Draft");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_approve_blocked_by_new_suspect_stays_in_review(pool: PgPool) {
    let app = build_router(pool);
    let (zone, hazard) = zone_and_hazard(&app).await;

    let (status, _) = post(&app, &hazard["id"], "submit", SAM, None).await;
    assert_eq!(status, StatusCode::OK);
    // Upstream zone is revised while the hazard waits for approval
    let (status, _) = post(&app, &zone["id"], "revise", JORDAN, None).await;
    assert_eq!(status, StatusCode::OK);

    let (status, err) = post(&app, &hazard["id"], "approve", PRIYA, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "CONFLICT");
    let item = get(
        &app,
        &format!("/api/items/{}", hazard["id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(item["lifecycle_state"], "InReview");

    // The approver sends it back to Draft to fix
    let (status, _) = post(
        &app,
        &hazard["id"],
        "reject",
        PRIYA,
        Some(json!({ "comment": "Zone changed, re-check" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_patch_in_review_returns_409(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    let (_, submitted) = post(&app, &bolt["id"], "submit", SAM, None).await;

    let (status, err) = send(
        &app,
        Method::PATCH,
        &format!("/api/items/{}", bolt["id"].as_str().unwrap()),
        Some(SAM),
        Some(json!({ "properties": { "name": "Bolt M8" }, "expected_updated_at": submitted["updated_at"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "RECORD_LOCKED");
    assert!(err["error"]["message"]
        .as_str()
        .unwrap()
        .contains("waiting for approval"));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_second_decision_returns_409(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    post(&app, &bolt["id"], "submit", SAM, None).await;

    // Two approvers decide at the same moment: exactly one wins.
    let reject_body = Some(json!({ "comment": "Not yet" }));
    let (a, b) = tokio::join!(
        post(&app, &bolt["id"], "approve", PRIYA, None),
        post(&app, &bolt["id"], "reject", ALEX, reject_body),
    );
    let statuses = [a.0, b.0];
    assert_eq!(
        statuses.iter().filter(|s| **s == StatusCode::OK).count(),
        1,
        "{:?} {:?}",
        a,
        b
    );
    let loser = if a.0 == StatusCode::OK { b.1 } else { a.1 };
    assert!(loser["error"]["message"]
        .as_str()
        .unwrap()
        .starts_with("No longer in review"));

    // And a late decision after the fact gets the same answer
    let (status, err) = post(&app, &bolt["id"], "approve", ALEX, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(err["error"]["message"]
        .as_str()
        .unwrap()
        .starts_with("No longer in review"));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_release_requires_in_review(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;

    let (status, _) = post(&app, &bolt["id"], "release", PRIYA, None).await;
    assert_eq!(status, StatusCode::CONFLICT);

    post(&app, &bolt["id"], "submit", SAM, None).await;
    let (status, released) = post(&app, &bolt["id"], "release", PRIYA, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(released["lifecycle_state"], "Released");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_approvals_inbox_lists_pending(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    let nut = create_item(
        &app,
        "parts",
        Some(JORDAN),
        json!({ "properties": { "name": "Nut" } }),
    )
    .await;
    create_item(
        &app,
        "parts",
        Some(SAM),
        json!({ "properties": { "name": "Washer" } }),
    )
    .await;

    post(
        &app,
        &bolt["id"],
        "submit",
        SAM,
        Some(json!({ "note": "First" })),
    )
    .await;
    post(&app, &nut["id"], "submit", JORDAN, None).await;

    let inbox = get(&app, "/api/approvals").await;
    let inbox = inbox.as_array().unwrap();
    assert_eq!(inbox.len(), 2);
    assert_eq!(inbox[0]["item"]["id"], bolt["id"]);
    assert_eq!(inbox[0]["submitted_by"], "Sam Lee");
    assert_eq!(inbox[0]["note"], "First");
    assert_eq!(inbox[0]["type_slug"], "parts");
    assert_eq!(inbox[1]["item"]["id"], nut["id"]);
    assert_eq!(inbox[1]["submitted_by"], "Jordan Taylor");
    assert!(inbox[1]["note"].is_null());

    post(&app, &bolt["id"], "approve", PRIYA, None).await;
    let inbox = get(&app, "/api/approvals").await;
    assert_eq!(inbox.as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_submit_accepts_empty_json_body(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    // Content-Type: application/json with no body is fine: no note
    let req = axum::http::Request::builder()
        .method(Method::POST)
        .uri(format!(
            "/api/items/{}/submit",
            bolt["id"].as_str().unwrap()
        ))
        .header("Content-Type", "application/json")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = tower::ServiceExt::oneshot(app.clone(), req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}
