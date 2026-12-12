//! Saved grid views. Each person keeps their own named layouts per table:
//! column order, widths, hidden and frozen columns, sorts and filters. The
//! layout is stored as the browser sent it; the server only checks that it is
//! a JSON object of reasonable size.
//!
//! Views are personal display settings, not product data, so they write no
//! audit or outbox rows. Another person's view is a 404, never a 403, so ids
//! don't reveal what others have saved.

use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::Actor;
use crate::error::{AppError, AppResult};
use crate::routes::items::hydrate::get_item_type_by_slug;

/// Views one person can keep on one table.
const MAX_VIEWS: i64 = 50;
const MAX_NAME: usize = 80;
/// Serialized size limit for a view's layout.
const MAX_STATE_BYTES: usize = 64 * 1024;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct SavedView {
    pub id: Uuid,
    pub name: String,
    pub state: Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const VIEW_COLUMNS: &str = "id, name, state, created_at, updated_at";

#[derive(Debug, Deserialize)]
pub struct CreateView {
    pub name: String,
    #[serde(default)]
    pub state: Value,
}

#[derive(Debug, Deserialize)]
pub struct UpdateView {
    pub name: Option<String>,
    pub state: Option<Value>,
}

fn clean_name(name: &str) -> AppResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::field("name", "Give the view a name"));
    }
    if name.chars().count() > MAX_NAME {
        return Err(AppError::field(
            "name",
            format!("Keep the name under {} characters", MAX_NAME),
        ));
    }
    Ok(name.to_string())
}

fn check_state(state: &Value) -> AppResult<()> {
    if !state.is_object() {
        return Err(AppError::field("state", "The layout must be a JSON object"));
    }
    if state.to_string().len() > MAX_STATE_BYTES {
        return Err(AppError::field("state", "The layout is too large to save"));
    }
    Ok(())
}

/// A unique-index hit on (user, table, lower(name)) as a friendly 409.
fn name_taken(err: sqlx::Error, name: &str) -> AppError {
    match &err {
        sqlx::Error::Database(db) if db.constraint() == Some("saved_views_name_idx") => {
            AppError::Conflict(format!("You already have a view called \"{}\"", name))
        }
        _ => AppError::Database(err),
    }
}

/// `GET /api/item-types/{slug}/views`: the acting person's views, by name.
pub async fn list_views(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(slug): Path<String>,
) -> AppResult<Json<Vec<SavedView>>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let views = sqlx::query_as::<_, SavedView>(&format!(
        "SELECT {} FROM saved_views WHERE user_id = $1 AND item_type_id = $2 ORDER BY lower(name)",
        VIEW_COLUMNS
    ))
    .bind(actor.id)
    .bind(item_type.id)
    .fetch_all(&pool)
    .await?;
    Ok(Json(views))
}

/// `POST /api/item-types/{slug}/views` `{ name, state }`
pub async fn create_view(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(slug): Path<String>,
    Json(input): Json<CreateView>,
) -> AppResult<Json<SavedView>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let name = clean_name(&input.name)?;
    let state = if input.state.is_null() {
        json!({})
    } else {
        input.state
    };
    check_state(&state)?;

    let mut tx = pool.begin().await?;
    // One person saving twice at once can't pass the limit
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(actor.id)
        .execute(&mut *tx)
        .await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM saved_views WHERE user_id = $1 AND item_type_id = $2",
    )
    .bind(actor.id)
    .bind(item_type.id)
    .fetch_one(&mut *tx)
    .await?;
    if count >= MAX_VIEWS {
        return Err(AppError::Conflict(format!(
            "You can keep at most {} views on a table",
            MAX_VIEWS
        )));
    }
    let view = sqlx::query_as::<_, SavedView>(&format!(
        r#"INSERT INTO saved_views (id, user_id, item_type_id, name, state)
           VALUES ($1, $2, $3, $4, $5) RETURNING {}"#,
        VIEW_COLUMNS
    ))
    .bind(Uuid::now_v7())
    .bind(actor.id)
    .bind(item_type.id)
    .bind(&name)
    .bind(&state)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| name_taken(e, &name))?;
    tx.commit().await?;
    Ok(Json(view))
}

/// `PATCH /api/item-types/{slug}/views/{id}` `{ name?, state? }`: rename or
/// overwrite the layout of one of the acting person's views.
pub async fn update_view(
    State(pool): State<PgPool>,
    actor: Actor,
    Path((slug, view_id)): Path<(String, Uuid)>,
    Json(input): Json<UpdateView>,
) -> AppResult<Json<SavedView>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let name = input.name.as_deref().map(clean_name).transpose()?;
    if let Some(state) = &input.state {
        check_state(state)?;
    }
    let view = sqlx::query_as::<_, SavedView>(&format!(
        r#"UPDATE saved_views
           SET name = COALESCE($4, name), state = COALESCE($5, state), updated_at = now()
           WHERE id = $1 AND user_id = $2 AND item_type_id = $3
           RETURNING {}"#,
        VIEW_COLUMNS
    ))
    .bind(view_id)
    .bind(actor.id)
    .bind(item_type.id)
    .bind(&name)
    .bind(&input.state)
    .fetch_optional(&pool)
    .await
    .map_err(|e| name_taken(e, name.as_deref().unwrap_or("")))?
    .ok_or_else(|| AppError::NotFound("View not found".into()))?;
    Ok(Json(view))
}

/// `DELETE /api/item-types/{slug}/views/{id}`
pub async fn delete_view(
    State(pool): State<PgPool>,
    actor: Actor,
    Path((slug, view_id)): Path<(String, Uuid)>,
) -> AppResult<Json<Value>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let deleted =
        sqlx::query("DELETE FROM saved_views WHERE id = $1 AND user_id = $2 AND item_type_id = $3")
            .bind(view_id)
            .bind(actor.id)
            .bind(item_type.id)
            .execute(&pool)
            .await?
            .rows_affected();
    if deleted == 0 {
        return Err(AppError::NotFound("View not found".into()));
    }
    Ok(Json(json!({ "deleted": view_id })))
}
