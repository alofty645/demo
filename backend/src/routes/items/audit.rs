use axum::{
    extract::{Path, State},
    Json,
};
use sqlx::PgPool;
use std::collections::HashMap;
use uuid::Uuid;

use crate::audit::{link_target_id, record_labels};
use crate::error::{AppError, AppResult};
use crate::models::*;

pub async fn get_item_audit(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Vec<AuditLogWithRevision>>> {
    let item =
        sqlx::query_as::<_, Item>(&format!("SELECT {} FROM items WHERE id = $1", ITEM_COLUMNS))
            .bind(id)
            .fetch_optional(&pool)
            .await?
            .ok_or_else(|| AppError::NotFound("Record not found".to_string()))?;

    // Get all revisions of this item_code
    let revisions: Vec<(Uuid, String)> = sqlx::query_as(
        r#"SELECT id, revision FROM items WHERE item_type_id = $1 AND item_code = $2"#,
    )
    .bind(item.item_type_id)
    .bind(&item.item_code)
    .fetch_all(&pool)
    .await?;

    let revision_map: HashMap<Uuid, String> = revisions.into_iter().collect();
    let item_ids: Vec<Uuid> = revision_map.keys().copied().collect();

    // Get all audit logs for all revisions
    let logs = sqlx::query_as::<_, AuditLog>(
        r#"SELECT id, item_id, action, field_key, old_value, new_value, changed_by, changed_by_id, changed_at, comment
           FROM audit_logs WHERE item_id = ANY($1)
           ORDER BY changed_at, id"#,
    )
    .bind(&item_ids)
    .fetch_all(&pool)
    .await?;

    let target_ids: Vec<Uuid> = logs
        .iter()
        .filter_map(|l| link_target_id(&l.action, &l.old_value, &l.new_value))
        .collect();
    let labels = record_labels(&pool, &target_ids).await?;

    let result: Vec<AuditLogWithRevision> = logs
        .into_iter()
        .map(|log| {
            let revision = revision_map.get(&log.item_id).cloned().unwrap_or_default();
            let link_target = link_target_id(&log.action, &log.old_value, &log.new_value)
                .and_then(|id| labels.get(&id).cloned());
            AuditLogWithRevision {
                log,
                revision,
                link_target,
            }
        })
        .collect();

    Ok(Json(result))
}
