use axum::{extract::State, Json};
use sqlx::PgPool;

use crate::actor::Actor;
use crate::error::AppResult;

pub async fn list_users(State(pool): State<PgPool>) -> AppResult<Json<Vec<Actor>>> {
    let users = sqlx::query_as::<_, Actor>("SELECT id, name, title, role FROM users ORDER BY name")
        .fetch_all(&pool)
        .await?;
    Ok(Json(users))
}
