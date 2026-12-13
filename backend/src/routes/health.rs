use axum::{extract::State, http::StatusCode, Json};
use serde_json::{json, Value};
use sqlx::PgPool;

/// `GET /api/health`: 200 `{ status: "ok", db: "ok" }`, or 503 with
/// `status: "error"` when the database can't be reached, so container health
/// checks and load balancers stop sending traffic to an API that can't serve it.
pub async fn health_check(State(pool): State<PgPool>) -> (StatusCode, Json<Value>) {
    let db_ok = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(&pool),
    )
    .await
    .is_ok_and(|r| r.is_ok());
    if db_ok {
        (StatusCode::OK, Json(json!({ "status": "ok", "db": "ok" })))
    } else {
        tracing::error!("Health check: database unreachable");
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "status": "error", "db": "error" })),
        )
    }
}
