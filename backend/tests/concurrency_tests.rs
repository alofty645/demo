use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use http_body_util::BodyExt;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const PRIYA: &str = "00000000-0000-7000-8000-000000000002";

async fn send(
    app: &axum::Router,
    method: Method,
    uri: &str,
    actor: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(a) = actor {
        builder = builder.header("X-Acting-As", a);
    }
    let req = match body {
        Some(b) => builder
            .header("Content-Type", "application/json")
            .body(Body::from(b.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, json)
}

async fn create_item(app: &axum::Router) -> Value {
    let (status, _) = send(
        app,
        Method::POST,
        "/api/item-types",
        None,
        Some(json!({ "name": "Parts", "code_prefix": "PRT", "fields": [{ "name": "Name", "data_type": "text" }] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, item) = send(
        app,
        Method::POST,
        "/api/item-types/parts/items",
        None,
        Some(json!({ "properties": { "name": "Bolt" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    item
}

#[sqlx::test(migrations = "./migrations")]
async fn test_patch_with_returned_updated_at_succeeds(pool: PgPool) {
    let app = build_router(pool);
    let item = create_item(&app).await;
    let uri = format!("/api/items/{}", item["id"].as_str().unwrap());

    let (status, edited) = send(
        &app,
        Method::PATCH,
        &uri,
        None,
        Some(json!({ "properties": { "name": "Bolt M8" }, "expected_updated_at": item["updated_at"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", edited);

    // The returned updated_at round-trips for the next edit
    let (status, body) = send(
        &app,
        Method::PATCH,
        &uri,
        None,
        Some(json!({ "properties": { "name": "Bolt M10" }, "expected_updated_at": edited["updated_at"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["properties"]["name"], "Bolt M10");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_patch_stale_updated_at_returns_409(pool: PgPool) {
    let app = build_router(pool);
    let item = create_item(&app).await;
    let uri = format!("/api/items/{}", item["id"].as_str().unwrap());

    let (status, _) = send(
        &app,
        Method::PATCH,
        &uri,
        Some(PRIYA),
        Some(json!({ "properties": { "name": "Bolt M8" }, "expected_updated_at": item["updated_at"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = send(
        &app,
        Method::PATCH,
        &uri,
        None,
        Some(json!({ "properties": { "name": "Bolt M12" }, "expected_updated_at": item["updated_at"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "EDIT_CONFLICT");
    assert_eq!(body["error"]["details"]["changed_by"], "Priya Shah");
    assert!(body["error"]["details"]["changed_at"].is_string());
    assert_eq!(
        body["error"]["details"]["current"]["properties"]["name"],
        "Bolt M8"
    );

    // The stale write did not land
    let (_, current) = send(&app, Method::GET, &uri, None, None).await;
    assert_eq!(current["properties"]["name"], "Bolt M8");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_patch_missing_expected_updated_at_returns_422(pool: PgPool) {
    let app = build_router(pool);
    let item = create_item(&app).await;
    let uri = format!("/api/items/{}", item["id"].as_str().unwrap());

    let (status, body) = send(
        &app,
        Method::PATCH,
        &uri,
        None,
        Some(json!({ "properties": { "name": "Bolt M8" } })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "VALIDATION_FAILED");
    assert!(body["error"]["details"]["expected_updated_at"].is_string());
}

#[sqlx::test(migrations = "./migrations")]
async fn test_patch_after_release_with_stale_form_is_rejected(pool: PgPool) {
    let app = build_router(pool);
    let item = create_item(&app).await;
    let id = item["id"].as_str().unwrap();

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/items/{}/release", id),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = send(
        &app,
        Method::PATCH,
        &format!("/api/items/{}", id),
        None,
        Some(json!({ "properties": { "name": "Bolt M8" }, "expected_updated_at": item["updated_at"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"]["code"] == "CONFLICT" || body["error"]["code"] == "EDIT_CONFLICT");
}
