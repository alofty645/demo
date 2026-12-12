//! Audit trail and outbox rows. Callers pass their open transaction so these
//! rows commit or roll back with the data change they describe.

use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::AppResult;

pub async fn insert_audit(
    conn: &mut PgConnection,
    item_id: Uuid,
    action: &str,
    field_key: Option<&str>,
    old_value: Option<serde_json::Value>,
    new_value: Option<serde_json::Value>,
    now: DateTime<Utc>,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, field_key, old_value, new_value, changed_by, changed_at)
           VALUES ($1, $2, $3, $4, $5, $6, 'engineer', $7)"#,
    )
    .bind(Uuid::now_v7())
    .bind(item_id)
    .bind(action)
    .bind(field_key)
    .bind(old_value)
    .bind(new_value)
    .bind(now)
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
