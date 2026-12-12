mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::json;
use sqlx::PgPool;

async fn brackets_table(app: &axum::Router) -> serde_json::Value {
    create_table(
        app,
        json!({ "name": "Brackets", "id_mode": "user", "fields": [{ "name": "Name", "data_type": "text" }] }),
    )
    .await
}

async fn try_create(
    app: &axum::Router,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    send(
        app,
        Method::POST,
        "/api/item-types/brackets/items",
        None,
        Some(body),
    )
    .await
}

#[sqlx::test(migrations = "./migrations")]
async fn test_user_id_mode_uses_given_code(pool: PgPool) {
    let app = build_router(pool);
    let table = brackets_table(&app).await;
    assert_eq!(table["id_mode"], "user");
    assert!(table["code_prefix"].as_str().unwrap().starts_with("BRACKE"));

    let item = create_record(
        &app,
        "brackets",
        json!({ "item_code": "BRK-1042", "properties": { "name": "Steel" } }),
    )
    .await;
    assert_eq!(item["item_code"], "BRK-1042");
    assert_eq!(item["revision"], "A");

    // Release and revise keep the team's number
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/items/{}/release", id(&item)),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, rev_b) = send(
        &app,
        Method::POST,
        &format!("/api/items/{}/revise", id(&item)),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rev_b["item_code"], "BRK-1042");
    assert_eq!(rev_b["revision"], "B");

    let (_, found) = send(&app, Method::GET, "/api/search?q=brk-1042", None, None).await;
    assert_eq!(found[0]["item_code"], "BRK-1042");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_user_id_mode_requires_code(pool: PgPool) {
    let app = build_router(pool);
    brackets_table(&app).await;
    for body in [json!({ "properties": {} }), json!({ "item_code": "  " })] {
        let (status, res) = try_create(&app, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(res["error"]["details"]["item_code"].is_string());
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn test_user_id_duplicate_rejected(pool: PgPool) {
    let app = build_router(pool);
    brackets_table(&app).await;
    create_record(&app, "brackets", json!({ "item_code": "BRK-1042" })).await;
    let (status, res) = try_create(&app, json!({ "item_code": "BRK-1042" })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        res["error"]["details"]["item_code"],
        "Already used by BRK-1042"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_user_id_bad_format_rejected(pool: PgPool) {
    let app = build_router(pool);
    brackets_table(&app).await;
    for bad in ["bad code!", "-leading", &"X".repeat(65)] {
        let (status, res) = try_create(&app, json!({ "item_code": bad })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", bad);
        assert!(res["error"]["details"]["item_code"].is_string());
    }
    for good in ["12-345.A", "a/b_c"] {
        create_record(&app, "brackets", json!({ "item_code": good })).await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn test_auto_mode_rejects_given_code(pool: PgPool) {
    let app = build_router(pool);
    let table = create_table(&app, json!({ "name": "Parts", "code_prefix": "PRT" })).await;
    assert_eq!(table["id_mode"], "auto");
    let (status, res) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/items",
        None,
        Some(json!({ "item_code": "BRK-1042" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(res["error"]["details"]["item_code"].is_string());

    let item = create_record(&app, "parts", empty()).await;
    assert_eq!(item["item_code"], "PRT-001");

    // An auto table still needs its prefix
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/item-types",
        None,
        Some(json!({ "name": "Other" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
