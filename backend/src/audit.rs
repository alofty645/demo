//! Audit trail and outbox rows. Callers pass their open transaction so these
//! rows commit or roll back with the data change they describe.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::actor::Actor;
use crate::error::AppResult;

#[allow(clippy::too_many_arguments)]
pub async fn insert_audit(
    conn: &mut PgConnection,
    actor: &Actor,
    item_id: Uuid,
    action: &str,
    field_key: Option<&str>,
    old_value: Option<serde_json::Value>,
    new_value: Option<serde_json::Value>,
    now: DateTime<Utc>,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, field_key, old_value, new_value,
                                   changed_by, changed_by_id, changed_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)"#,
    )
    .bind(Uuid::now_v7())
    .bind(item_id)
    .bind(action)
    .bind(field_key)
    .bind(old_value)
    .bind(new_value)
    .bind(&actor.name)
    .bind(actor.user_ref())
    .bind(now)
    .execute(conn)
    .await?;
    Ok(())
}

/// An audit row carrying a free-text comment (submit note, reject reason).
#[allow(clippy::too_many_arguments)]
pub async fn insert_audit_with_comment(
    conn: &mut PgConnection,
    actor: &Actor,
    item_id: Uuid,
    action: &str,
    old_state: &str,
    new_state: &str,
    comment: Option<&str>,
    now: DateTime<Utc>,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, field_key, old_value, new_value,
                                   changed_by, changed_by_id, changed_at, comment)
           VALUES ($1, $2, $3, 'lifecycle_state', $4, $5, $6, $7, $8, $9)"#,
    )
    .bind(Uuid::now_v7())
    .bind(item_id)
    .bind(action)
    .bind(serde_json::json!(old_state))
    .bind(serde_json::json!(new_state))
    .bind(&actor.name)
    .bind(actor.user_ref())
    .bind(now)
    .bind(comment)
    .execute(conn)
    .await?;
    Ok(())
}

/// An audit row with explicit values and a comment (approval step decisions).
#[allow(clippy::too_many_arguments)]
pub async fn insert_audit_commented(
    conn: &mut PgConnection,
    actor: &Actor,
    item_id: Uuid,
    action: &str,
    field_key: Option<&str>,
    old_value: Option<serde_json::Value>,
    new_value: Option<serde_json::Value>,
    comment: Option<&str>,
    now: DateTime<Utc>,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, field_key, old_value, new_value,
                                   changed_by, changed_by_id, changed_at, comment)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"#,
    )
    .bind(Uuid::now_v7())
    .bind(item_id)
    .bind(action)
    .bind(field_key)
    .bind(old_value)
    .bind(new_value)
    .bind(&actor.name)
    .bind(actor.user_ref())
    .bind(now)
    .bind(comment)
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn insert_outbox(
    conn: &mut PgConnection,
    aggregate_type: &str,
    aggregate_id: Uuid,
    event_type: &str,
    payload: serde_json::Value,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO outbox_events (id, aggregate_type, aggregate_id, event_type, payload)
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(Uuid::now_v7())
    .bind(aggregate_type)
    .bind(aggregate_id)
    .bind(event_type)
    .bind(payload)
    .execute(conn)
    .await?;
    Ok(())
}

/// The IMPORT row for one record written by a spreadsheet import.
pub async fn insert_import_audit(
    conn: &mut PgConnection,
    actor: &Actor,
    item_id: Uuid,
    old_value: Option<serde_json::Value>,
    new_value: Option<serde_json::Value>,
    batch_id: Uuid,
    now: DateTime<Utc>,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, old_value, new_value,
                                   changed_by, changed_by_id, changed_at, import_batch_id)
           VALUES ($1, $2, 'IMPORT', $3, $4, $5, $6, $7, $8)"#,
    )
    .bind(Uuid::now_v7())
    .bind(item_id)
    .bind(old_value)
    .bind(new_value)
    .bind(&actor.name)
    .bind(actor.user_ref())
    .bind(now)
    .bind(batch_id)
    .execute(conn)
    .await?;
    Ok(())
}

/// The record a link audit row points at: the added or removed target, or the
/// revised target of a MARK_SUSPECT row.
pub fn link_target_id(
    action: &str,
    old_value: &Option<serde_json::Value>,
    new_value: &Option<serde_json::Value>,
) -> Option<Uuid> {
    let value = match action {
        "ADD_LINK" => new_value.as_ref(),
        "REMOVE_LINK" => old_value.as_ref(),
        "MARK_SUSPECT" => new_value.as_ref().and_then(|v| v.get("target_item_id")),
        _ => None,
    }?;
    Uuid::parse_str(value.as_str()?).ok()
}

/// "CODE Rev X" for each record id, in one query.
pub async fn record_labels(pool: &PgPool, ids: &[Uuid]) -> AppResult<HashMap<Uuid, String>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, item_code || ' Rev ' || revision FROM items WHERE id = ANY($1)")
            .bind(ids)
            .fetch_all(pool)
            .await?;
    Ok(rows.into_iter().collect())
}
