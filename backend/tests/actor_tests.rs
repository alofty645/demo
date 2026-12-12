use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use http_body_util::BodyExt;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const SAM: &str = "00000000-0000-7000-8000-000000000001";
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

async fn create_item(app: &axum::Router, actor: Option<&str>) -> Value {
    let (status, _) = send(
        app,
        Method::POST,
        "/api/item-types",
        actor,
        Some(json!({ "name": "Parts", "code_prefix": "PRT", "fields": [{ "name": "Name", "data_type": "text" }] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, item) = send(
        app,
        Method::POST,
        "/api/item-types/parts/items",
        actor,
        Some(json!({ "properties": { "name": "Bolt" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    item
}

#[sqlx::test(migrations = "./migrations")]
async fn test_write_records_acting_user(pool: PgPool) {
    let app = build_router(pool.clone());
    let item = create_item(&app, Some(PRIYA)).await;
    let id = item["id"].as_str().unwrap();

    let (status, audit) = send(
        &app,
        Method::GET,
        &format!("/api/items/{}/audit", id),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(audit[0]["changed_by"], "Priya Shah");

    let (created_by, created_by_id): (String, Option<uuid::Uuid>) =
        sqlx::query_as("SELECT created_by, created_by_id FROM items WHERE id = $1::uuid")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(created_by, "Priya Shah");
    assert_eq!(created_by_id.map(|u| u.to_string()).as_deref(), Some(PRIYA));

    // Release by a different user is stamped with that user
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/items/{}/submit", id),
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/items/{}/release", id),
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, audit) = send(
        &app,
        Method::GET,
        &format!("/api/items/{}/audit", id),
        None,
        None,
    )
    .await;
    let release = audit
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "RELEASE")
        .unwrap();
    assert_eq!(release["changed_by"], "Sam Lee");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_missing_actor_defaults_to_sam(pool: PgPool) {
    let app = build_router(pool);
    let item = create_item(&app, None).await;
    let (_, audit) = send(
        &app,
        Method::GET,
        &format!("/api/items/{}/audit", item["id"].as_str().unwrap()),
        None,
        None,
    )
    .await;
    assert_eq!(audit[0]["changed_by"], "Sam Lee");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_unknown_actor_returns_400(pool: PgPool) {
    let app = build_router(pool);
    for bad in ["00000000-0000-7000-8000-0000000000ff", "not-a-uuid"] {
        let (status, body) = send(
            &app,
            Method::POST,
            "/api/item-types",
            Some(bad),
            Some(json!({ "name": "Parts", "code_prefix": "PRT", "fields": [] })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "header {}", bad);
        assert_eq!(body["error"]["code"], "BAD_REQUEST");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn test_list_users(pool: PgPool) {
    let app = build_router(pool);
    let (status, users) = send(&app, Method::GET, "/api/users", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let users = users.as_array().unwrap();
    assert_eq!(users.len(), 4);
    let priya = users.iter().find(|u| u["id"] == PRIYA).unwrap();
    assert_eq!(priya["name"], "Priya Shah");
    assert_eq!(priya["title"], "Engineering Manager");
    assert_eq!(priya["role"], "Approver");
}
