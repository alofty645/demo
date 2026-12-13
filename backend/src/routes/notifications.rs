//! The acting user's in-app notifications.
//!
//! - `GET /api/notifications?limit=30` → `{ unread_count, notifications }`, newest first
//! - `POST /api/notifications/{id}/read` → 204 (404 if it isn't yours)
//! - `POST /api/notifications/read-all` → 204

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::Actor;
use crate::error::{AppError, AppResult};

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Notification {
    pub id: Uuid,
    pub kind: String,
    pub title: String,
    pub body: Option<String>,
    pub actor_name: Option<String>,
    pub item_id: Option<Uuid>,
    /// The record's table, to open it
    pub type_slug: Option<String>,
    /// A kept report (`report_ready`) and its dashboard, to open it
    pub snapshot_id: Option<Uuid>,
    pub dashboard_id: Option<Uuid>,
    /// A design draft to review or that was decided
    pub draft_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub read_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct NotificationList {
    pub unread_count: i64,
    pub notifications: Vec<Notification>,
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub limit: Option<i64>,
}

pub async fn list_notifications(
    State(pool): State<PgPool>,
    actor: Actor,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<NotificationList>> {
    let limit = query.limit.unwrap_or(30).clamp(1, 100);
    let notifications = sqlx::query_as::<_, Notification>(
        r#"SELECT n.id, n.kind, n.title, n.body, n.actor_name, n.item_id, t.slug AS type_slug,
                  n.snapshot_id, r.dashboard_id, n.draft_id, n.created_at, n.read_at
           FROM notifications n
           LEFT JOIN items i ON i.id = n.item_id
           LEFT JOIN item_types t ON t.id = i.item_type_id
           LEFT JOIN report_snapshots r ON r.id = n.snapshot_id
           WHERE n.user_id = $1
           ORDER BY n.created_at DESC, n.id DESC
           LIMIT $2"#,
    )
    .bind(actor.id)
    .bind(limit)
    .fetch_all(&pool)
    .await?;
    let unread_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications WHERE user_id = $1 AND read_at IS NULL",
    )
    .bind(actor.id)
    .fetch_one(&pool)
    .await?;
    Ok(Json(NotificationList {
        unread_count,
        notifications,
    }))
}

pub async fn mark_read(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
) -> AppResult<StatusCode> {
    let found = sqlx::query(
        "UPDATE notifications SET read_at = COALESCE(read_at, NOW()) WHERE id = $1 AND user_id = $2",
    )
    .bind(id)
    .bind(actor.id)
    .execute(&pool)
    .await?
    .rows_affected();
    if found == 0 {
        return Err(AppError::NotFound("Notification not found".to_string()));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn mark_all_read(State(pool): State<PgPool>, actor: Actor) -> AppResult<StatusCode> {
    sqlx::query("UPDATE notifications SET read_at = NOW() WHERE user_id = $1 AND read_at IS NULL")
        .bind(actor.id)
        .execute(&pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
