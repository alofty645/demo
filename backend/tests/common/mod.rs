//! Shared helpers for the activity and approval tests.
#![allow(dead_code)]

use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

pub const SAM: &str = "00000000-0000-7000-8000-000000000001";
pub const PRIYA: &str = "00000000-0000-7000-8000-000000000002";
pub const ALEX: &str = "00000000-0000-7000-8000-000000000003";
pub const JORDAN: &str = "00000000-0000-7000-8000-000000000004";

pub async fn send_raw(
    app: &axum::Router,
    method: Method,
    uri: &str,
    actor: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, String) {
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
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

pub async fn send(
    app: &axum::Router,
    method: Method,
    uri: &str,
    actor: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, text) = send_raw(app, method, uri, actor, body).await;
    let json = if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap()
    };
    (status, json)
}

pub async fn create_type(app: &axum::Router, name: &str, prefix: &str, fields: Value) -> Value {
    let (status, body) = send(
        app,
        Method::POST,
        "/api/item-types",
        None,
        Some(json!({ "name": name, "code_prefix": prefix, "fields": fields })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    body
}

pub async fn create_item(
    app: &axum::Router,
    slug: &str,
    actor: Option<&str>,
    body: Value,
) -> Value {
    let (status, item) = send(
        app,
        Method::POST,
        &format!("/api/item-types/{}/items", slug),
        actor,
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", item);
    item
}

/// A Parts table with one Draft part "Bolt", created by Sam.
pub async fn parts_with_bolt(app: &axum::Router) -> Value {
    create_type(
        app,
        "Parts",
        "PRT",
        json!([{ "name": "Name", "data_type": "text" }]),
    )
    .await;
    create_item(
        app,
        "parts",
        Some(SAM),
        json!({ "properties": { "name": "Bolt" } }),
    )
    .await
}

pub async fn post(
    app: &axum::Router,
    id: &Value,
    action: &str,
    actor: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        &format!("/api/items/{}/{}", id.as_str().unwrap(), action),
        Some(actor),
        body,
    )
    .await
}

pub async fn get(app: &axum::Router, uri: &str) -> Value {
    let (status, body) = send(app, Method::GET, uri, None, None).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    body
}

// Helpers for the rules, identity and multi-link tests

/// POST and assert 200, returning the body.
pub async fn post_ok(app: &axum::Router, uri: &str, body: Value) -> Value {
    let (status, json) = send(app, Method::POST, uri, None, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "POST {} -> {}", uri, json);
    json
}

pub async fn create_table(app: &axum::Router, body: Value) -> Value {
    post_ok(app, "/api/item-types", body).await
}

pub async fn create_record(app: &axum::Router, slug: &str, body: Value) -> Value {
    post_ok(app, &format!("/api/item-types/{}/items", slug), body).await
}

pub async fn patch_item(app: &axum::Router, item: &Value, body: Value) -> (StatusCode, Value) {
    let mut body = body;
    body["expected_updated_at"] = item["updated_at"].clone();
    send(
        app,
        Method::PATCH,
        &format!("/api/items/{}", item["id"].as_str().unwrap()),
        None,
        Some(body),
    )
    .await
}

pub async fn get_item(app: &axum::Router, id: &str) -> Value {
    let (status, json) = send(app, Method::GET, &format!("/api/items/{}", id), None, None).await;
    assert_eq!(status, StatusCode::OK);
    json
}

pub fn id(v: &Value) -> &str {
    v["id"].as_str().unwrap()
}

pub fn empty() -> Value {
    json!({})
}

/// Submit for review, then release. Returns the first refusal, if any.
pub async fn submit_and_release(app: &axum::Router, item_id: &str) -> (StatusCode, Value) {
    let (status, body) = send(
        app,
        Method::POST,
        &format!("/api/items/{}/submit", item_id),
        None,
        None,
    )
    .await;
    if status != StatusCode::OK {
        return (status, body);
    }
    send(
        app,
        Method::POST,
        &format!("/api/items/{}/release", item_id),
        None,
        None,
    )
    .await
}
