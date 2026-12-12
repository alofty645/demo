mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::json;
use sqlx::PgPool;

async fn fixture(pool: PgPool) -> axum::Router {
    let app = build_router(pool);
    create_type(
        &app,
        "Parts",
        "PRT",
        json!([{ "name": "Name", "data_type": "text" }]),
    )
    .await;
    app
}

const VIEWS: &str = "/api/item-types/parts/views";

#[sqlx::test]
async fn views_are_personal_and_named_once(pool: PgPool) {
    let app = fixture(pool).await;
    let layout = json!({ "sort": { "sortModel": [{ "colId": "name", "sort": "asc" }] } });

    let (status, view) = send(
        &app,
        Method::POST,
        VIEWS,
        Some(SAM),
        Some(json!({ "name": "  By name ", "state": layout })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", view);
    assert_eq!(view["name"], "By name");
    assert_eq!(view["state"], layout);

    // Same name in another case is taken for Sam, but free for Priya
    let (status, body) = send(
        &app,
        Method::POST,
        VIEWS,
        Some(SAM),
        Some(json!({ "name": "BY NAME", "state": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
    let (status, _) = send(
        &app,
        Method::POST,
        VIEWS,
        Some(PRIYA),
        Some(json!({ "name": "By name", "state": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Each person lists only their own
    let (_, sams) = send(&app, Method::GET, VIEWS, Some(SAM), None).await;
    assert_eq!(sams.as_array().unwrap().len(), 1);
    assert_eq!(sams[0]["state"], layout);

    // Priya can't change or delete Sam's view
    let uri = format!("{}/{}", VIEWS, view["id"].as_str().unwrap());
    let (status, _) = send(
        &app,
        Method::PATCH,
        &uri,
        Some(PRIYA),
        Some(json!({ "name": "Mine" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(&app, Method::DELETE, &uri, Some(PRIYA), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Sam overwrites the layout and renames it
    let (status, updated) = send(
        &app,
        Method::PATCH,
        &uri,
        Some(SAM),
        Some(json!({ "name": "Heavy first", "state": { "columnVisibility": { "hiddenColIds": ["name"] } } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", updated);
    assert_eq!(updated["name"], "Heavy first");
    assert_eq!(
        updated["state"]["columnVisibility"]["hiddenColIds"][0],
        "name"
    );

    // Rename only keeps the layout
    let (_, renamed) = send(
        &app,
        Method::PATCH,
        &uri,
        Some(SAM),
        Some(json!({ "name": "Heavy" })),
    )
    .await;
    assert_eq!(renamed["state"], updated["state"]);

    let (status, _) = send(&app, Method::DELETE, &uri, Some(SAM), None).await;
    assert_eq!(status, StatusCode::OK);
    let (_, sams) = send(&app, Method::GET, VIEWS, Some(SAM), None).await;
    assert_eq!(sams.as_array().unwrap().len(), 0);
}

#[sqlx::test]
async fn views_reject_bad_input(pool: PgPool) {
    let app = fixture(pool).await;
    let (status, body) = send(
        &app,
        Method::POST,
        VIEWS,
        Some(SAM),
        Some(json!({ "name": "   ", "state": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body["error"]["details"]["name"].is_string());

    let (status, body) = send(
        &app,
        Method::POST,
        VIEWS,
        Some(SAM),
        Some(json!({ "name": "List", "state": [1, 2] })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body["error"]["details"]["state"].is_string());

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/item-types/nope/views",
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
