//! Revision history of one record and the compare between two revisions.

use axum::{
    extract::{Path, Query, State},
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::snapshot::{self, FieldChange};

use super::hydrate::{get_fields_for_type, load_item_type};

/// One revision of a record: who started it, who released it, and how many
/// columns changed from the revision before.
#[derive(Debug, Clone, Serialize)]
pub struct RevisionHistoryEntry {
    pub id: Uuid,
    pub revision: String,
    pub lifecycle_state: String,
    pub is_latest: bool,
    pub created_at: DateTime<Utc>,
    pub created_by: String,
    pub released_at: Option<DateTime<Utc>>,
    pub released_by: Option<String>,
    /// Last edit, by anyone, to this revision's values or links
    pub updated_at: DateTime<Utc>,
    /// Columns that differ from the previous revision (None for the first)
    pub changes_from_previous: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RevisionRef {
    pub id: Uuid,
    pub item_code: String,
    pub revision: String,
    pub lifecycle_state: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RevisionCompare {
    pub from: RevisionRef,
    pub to: RevisionRef,
    pub changes: Vec<FieldChange>,
}

#[derive(Debug, Deserialize)]
pub struct CompareQuery {
    pub from: Uuid,
    pub to: Uuid,
}

async fn load_item(pool: &PgPool, id: Uuid) -> AppResult<Item> {
    sqlx::query_as::<_, Item>(&format!("SELECT {} FROM items WHERE id = $1", ITEM_COLUMNS))
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound("Record not found".to_string()))
}

/// `GET /api/items/{id}/revisions`: every revision of the record, oldest first.
pub async fn get_item_revisions(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Vec<RevisionHistoryEntry>>> {
    let item = load_item(&pool, id).await?;
    let fields = get_fields_for_type(&pool, item.item_type_id).await?;

    let revisions = sqlx::query_as::<_, Item>(&format!(
        "SELECT {} FROM items WHERE item_type_id = $1 AND item_code = $2 ORDER BY created_at, id",
        ITEM_COLUMNS
    ))
    .bind(item.item_type_id)
    .bind(&item.item_code)
    .fetch_all(&pool)
    .await?;
    let ids: Vec<Uuid> = revisions.iter().map(|r| r.id).collect();

    // The release (direct or by approval) that made each revision Released
    let releases: Vec<(Uuid, DateTime<Utc>, String)> = sqlx::query_as(
        r#"SELECT DISTINCT ON (item_id) item_id, changed_at, changed_by
           FROM audit_logs
           WHERE item_id = ANY($1) AND action IN ('RELEASE', 'APPROVE')
           ORDER BY item_id, changed_at DESC, id DESC"#,
    )
    .bind(&ids)
    .fetch_all(&pool)
    .await?;
    let releases: std::collections::HashMap<Uuid, (DateTime<Utc>, String)> = releases
        .into_iter()
        .map(|(id, at, by)| (id, (at, by)))
        .collect();

    let mut conn = pool.acquire().await?;
    let snapshots = snapshot::load_snapshots(&mut conn, &revisions).await?;

    let mut out = Vec::with_capacity(revisions.len());
    for (i, rev) in revisions.iter().enumerate() {
        let changes_from_previous = i.checked_sub(1).map(|p| {
            snapshot::diff(&fields, &snapshots[&revisions[p].id], &snapshots[&rev.id]).len()
        });
        let release = releases.get(&rev.id);
        out.push(RevisionHistoryEntry {
            id: rev.id,
            revision: rev.revision.clone(),
            lifecycle_state: rev.lifecycle_state.clone(),
            is_latest: rev.is_latest,
            created_at: rev.created_at,
            created_by: rev.created_by.clone(),
            released_at: release.map(|r| r.0),
            released_by: release.map(|r| r.1.clone()),
            updated_at: rev.updated_at,
            changes_from_previous,
        });
    }
    Ok(Json(out))
}

/// `GET /api/items/compare?from=<id>&to=<id>`: what changed between two
/// revisions (or any two records) of the same table.
pub async fn compare_revisions(
    State(pool): State<PgPool>,
    Query(query): Query<CompareQuery>,
) -> AppResult<Json<RevisionCompare>> {
    let from = load_item(&pool, query.from).await?;
    let to = load_item(&pool, query.to).await?;
    if from.item_type_id != to.item_type_id {
        return Err(AppError::BadRequest(
            "Both records must be in the same table".to_string(),
        ));
    }
    let item_type = load_item_type(&pool, from.item_type_id).await?;
    let fields = get_fields_for_type(&pool, from.item_type_id).await?;

    let mut conn = pool.acquire().await?;
    let snapshots = snapshot::load_snapshots(&mut conn, &[from.clone(), to.clone()]).await?;
    let changes = snapshot::diff(&fields, &snapshots[&from.id], &snapshots[&to.id]);

    let as_ref = |i: &Item| RevisionRef {
        id: i.id,
        item_code: i.item_code.clone(),
        revision: i.revision.clone(),
        lifecycle_state: i.lifecycle_state.clone(),
        label: snapshot::label_for(i, &fields, item_type.label_field_key.as_deref()),
    };
    Ok(Json(RevisionCompare {
        from: as_ref(&from),
        to: as_ref(&to),
        changes,
    }))
}
