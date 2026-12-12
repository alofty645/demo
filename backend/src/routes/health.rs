use axum::{extract::State, Json};
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::error::AppResult;

pub async fn health_check(State(pool): State<PgPool>) -> AppResult<Json<Value>> {
    // Check database connectivity
    let db_status = match sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&pool)
        .await
    {
        Ok(_) => "ok",
        Err(_) => "error",
    };

    Ok(Json(json!({
        "status": "ok",
        "db": db_status
    })))
}
