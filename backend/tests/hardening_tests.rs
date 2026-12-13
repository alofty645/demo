//! Workstream A hardening: body limits, CORS, and no leaked internals.

mod common;

use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use http_body_util::BodyExt;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

use common::{send, PRIYA, SAM};

async fn send_raw(
    app: &axum::Router,
    req: Request<Body>,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, headers, json)
}

#[sqlx::test(migrations = "./migrations")]
async fn test_oversized_body_returns_413(pool: PgPool) {
    let app = build_router(pool);
    // ~1.5 MB of JSON, well under axum's 2 MB default, so only our 1 MB limit can reject it.
    let big = "x".repeat(1_500_000);
    let body = json!({ "name": "Parts", "code_prefix": "PRT", "description": big }).to_string();
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let (status, _, json) = send_raw(&app, req).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json["error"]["code"], "PAYLOAD_TOO_LARGE");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_body_under_limit_is_accepted(pool: PgPool) {
    let app = build_router(pool);
    let body = json!({ "name": "Parts", "code_prefix": "PRT", "description": "x".repeat(500_000) })
        .to_string();
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let (status, _, _) = send_raw(&app, req).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_internal_error_hides_details(pool: PgPool) {
    // Break the schema so the next write fails inside Postgres.
    sqlx::query("DROP TABLE outbox_events CASCADE")
        .execute(&pool)
        .await
        .unwrap();
    let app = build_router(pool);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({ "name": "Parts", "code_prefix": "PRT" }).to_string(),
        ))
        .unwrap();
    let (status, _, json) = send_raw(&app, req).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(json["error"]["code"], "INTERNAL_ERROR");
    assert_eq!(json["error"]["message"], "Internal server error");
    let text = json.to_string();
    for leak in ["SQL", "relation", "outbox_events", "does not exist"] {
        assert!(!text.contains(leak), "response leaked {leak:?}: {text}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn test_cors_rejects_other_origin(pool: PgPool) {
    let app = build_router(pool);
    let req = Request::builder()
        .method(Method::OPTIONS)
        .uri("/api/item-types")
        .header("Origin", "http://evil.example")
        .header("Access-Control-Request-Method", "POST")
        .body(Body::empty())
        .unwrap();
    let (_, headers, _) = send_raw(&app, req).await;
    assert!(headers.get("access-control-allow-origin").is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn test_cors_allows_app_origin(pool: PgPool) {
    let app = build_router(pool);
    let req = Request::builder()
        .method(Method::OPTIONS)
        .uri("/api/item-types")
        .header("Origin", "http://localhost:3000")
        .header("Access-Control-Request-Method", "PATCH")
        .header("Access-Control-Request-Headers", "content-type,x-acting-as")
        .body(Body::empty())
        .unwrap();
    let (_, headers, _) = send_raw(&app, req).await;
    assert_eq!(
        headers.get("access-control-allow-origin").unwrap(),
        "http://localhost:3000"
    );
}

/// Health is 200 while the database answers and 503 once it doesn't, so
/// container health checks stop routing to an API that can't serve.
#[sqlx::test(migrations = "./migrations")]
async fn test_health_reports_database_down_as_503(pool: PgPool) {
    let app = build_router(pool.clone());
    let req = || Request::get("/api/health").body(Body::empty()).unwrap();
    let (status, _, body) = send_raw(&app, req()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "status": "ok", "db": "ok" }));

    pool.close().await;
    let (status, _, body) = send_raw(&app, req()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["db"], "error");
}

// ------------------------------------------------------------ rate limits

#[sqlx::test(migrations = "./migrations")]
async fn test_windchill_calls_are_rate_limited_per_person(pool: PgPool) {
    use plm_api::rate_limit::RateLimits;
    let app = plm_api::build_router(pool).layer(axum::Extension(RateLimits::new(2, 0)));
    let uri = "/api/windchill/search?type=part&q=x";
    // Windchill is off in tests (409), but every call still counts
    for _ in 0..2 {
        let (status, _) = send(&app, Method::GET, uri, Some(SAM), None).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
    let req = Request::builder()
        .uri(uri)
        .header("X-Acting-As", SAM)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry: u64 = res.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=30).contains(&retry), "retry-after {retry}");
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"]["code"], "RATE_LIMITED");

    // Someone else has their own allowance; resolve shares Sam's
    let (status, _) = send(&app, Method::GET, uri, Some(PRIYA), None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/windchill/resolve",
        Some(SAM),
        Some(json!({ "type": "part", "number": "P-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}
