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
        &format!("/api/items/{}/submit", id),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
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
    assert_eq!(body["error"]["code"], "RECORD_LOCKED");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_conflict_names_the_editor_not_a_later_suspect_flag(pool: PgPool) {
    const JORDAN: &str = "00000000-0000-7000-8000-000000000004";
    let app = build_router(pool);
    let (_, parts) = send(
        &app,
        Method::POST,
        "/api/item-types",
        None,
        Some(json!({ "name": "Parts", "code_prefix": "PRT", "fields": [{ "name": "Name", "data_type": "text" }] })),
    )
    .await;
    let (_, _) = send(
        &app,
        Method::POST,
        "/api/item-types",
        None,
        Some(json!({ "name": "Assemblies", "code_prefix": "ASM", "fields": [
            { "name": "Name", "data_type": "text" },
            { "name": "Part", "data_type": "record_link", "config": { "target_item_type_id": parts["id"] } }
        ] })),
    )
    .await;
    let (_, part) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/items",
        None,
        Some(json!({ "properties": { "name": "Bolt" } })),
    )
    .await;
    let (status, asm) = send(
        &app,
        Method::POST,
        "/api/item-types/assemblies/items",
        None,
        Some(json!({ "properties": { "name": "Frame" }, "links": { "part": part["id"] } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", asm);
    let asm_uri = format!("/api/items/{}", asm["id"].as_str().unwrap());

    // Priya edits the assembly
    let (status, _) = send(
        &app,
        Method::PATCH,
        &asm_uri,
        Some(PRIYA),
        Some(json!({ "properties": { "name": "Frame v2" }, "expected_updated_at": asm["updated_at"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Jordan revises the part, which flags the assembly's link suspect (audit row on the assembly)
    let part_id = part["id"].as_str().unwrap();
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/items/{}/submit", part_id),
        Some(JORDAN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/items/{}/release", part_id),
        Some(JORDAN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/items/{}/revise", part_id),
        Some(JORDAN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Sam saves with the stale snapshot: the conflict names Priya, whose edit changed the record
    let (status, body) = send(
        &app,
        Method::PATCH,
        &asm_uri,
        None,
        Some(json!({ "properties": { "name": "Frame v3" }, "expected_updated_at": asm["updated_at"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["details"]["changed_by"], "Priya Shah");
}

/// An open transaction that has inserted into a table (as an import dry run
/// does until it rolls back) holds a `FOR KEY SHARE` lock on the table's row.
/// Creating a record in that table must not wait for it.
#[sqlx::test(migrations = "./migrations")]
async fn test_create_not_blocked_by_open_insert_in_same_table(pool: PgPool) {
    let app = build_router(pool.clone());
    let first = create_item(&app).await;
    let type_id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM item_types WHERE slug = 'parts'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(first["id"].is_string());

    let mut other = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM item_types WHERE id = $1 FOR KEY SHARE")
        .bind(type_id)
        .execute(&mut *other)
        .await
        .unwrap();

    let create = send(
        &app,
        Method::POST,
        "/api/item-types/parts/items",
        None,
        Some(json!({ "properties": { "name": "Nut" } })),
    );
    let (status, body) = tokio::time::timeout(std::time::Duration::from_secs(5), create)
        .await
        .expect("create waited on another transaction's foreign-key lock");
    assert_eq!(status, StatusCode::OK, "{body}");
    other.rollback().await.unwrap();
}
