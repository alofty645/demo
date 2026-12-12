//! Graph engine: explicit edges between records (`item_links`), link pinning
//! on release, suspect-flag propagation on revise, and lookup resolution.
//!
//! Functions that write take the caller's connection (normally its open
//! transaction), so link changes, their audit rows and outbox events commit
//! or roll back together with the handler's own change.

use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::actor::Actor;
use crate::audit::{insert_audit, insert_outbox};
use crate::error::{AppError, AppResult};
use crate::models::{FieldDefinition, Item, ItemLink, ITEM_COLUMNS};

const LINK_COLUMNS: &str = "id, source_item_id, source_field_key, target_item_id, \
     pinned_target_revision, is_suspect, metadata, created_at";

fn validation_error(field_key: &str, message: &str) -> AppError {
    AppError::Validation(
        [(field_key.to_string(), message.to_string())]
            .into_iter()
            .collect(),
    )
}

/// Parse a link target id string supplied by the client.
pub fn parse_target_id(field_key: &str, target_id_str: &str) -> AppResult<Uuid> {
    Uuid::parse_str(target_id_str).map_err(|_| validation_error(field_key, "Invalid UUID"))
}

/// Parse one entry of a PATCH `links` object: null clears the link, a UUID
/// string sets it, anything else is a validation error.
pub fn parse_link_value(field_key: &str, value: &serde_json::Value) -> AppResult<Option<Uuid>> {
    if value.is_null() {
        return Ok(None);
    }
    let s = value
        .as_str()
        .ok_or_else(|| validation_error(field_key, "Must be a UUID string or null"))?;
    parse_target_id(field_key, s).map(Some)
}

/// Create one outbound link from `source_id` via the `record_link` field
/// `field_key`. The target must exist, be of the field's configured type, and
/// be the latest revision.
pub async fn create_link(
    conn: &mut PgConnection,
    pool: &PgPool,
    source_id: Uuid,
    field_key: &str,
    target_id: Uuid,
    fields: &[FieldDefinition],
) -> AppResult<()> {
    let field = fields
        .iter()
        .find(|f| f.key == field_key && f.data_type == "record_link")
        .ok_or_else(|| validation_error(field_key, "Not a record_link field"))?;

    let target_type_id = field
        .config
        .get("target_item_type_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| validation_error(field_key, "Invalid field configuration"))?;

    let target =
        sqlx::query_as::<_, Item>(&format!("SELECT {} FROM items WHERE id = $1", ITEM_COLUMNS))
            .bind(target_id)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| validation_error(field_key, "Target item not found"))?;

    if target.item_type_id != target_type_id {
        return Err(validation_error(
            field_key,
            "Target item is not of the expected type",
        ));
    }
    if !target.is_latest {
        return Err(validation_error(
            field_key,
            "Target must be the latest revision",
        ));
    }

    sqlx::query(
        r#"INSERT INTO item_links (id, source_item_id, source_field_key, target_item_id)
           VALUES ($1, $2, $3, $4)"#,
    )
    .bind(Uuid::now_v7())
    .bind(source_id)
    .bind(field_key)
    .bind(target_id)
    .execute(conn)
    .await?;

    Ok(())
}

/// Point `source_id`'s `field_key` link at `new_target` (or remove it when
/// `None`), writing ADD_LINK / UPDATE_FIELD / REMOVE_LINK audit rows.
/// Returns whether anything changed.
#[allow(clippy::too_many_arguments)]
pub async fn set_link(
    conn: &mut PgConnection,
    actor: &Actor,
    pool: &PgPool,
    source_id: Uuid,
    field_key: &str,
    new_target: Option<Uuid>,
    fields: &[FieldDefinition],
    now: DateTime<Utc>,
) -> AppResult<bool> {
    let existing = sqlx::query_as::<_, ItemLink>(&format!(
        "SELECT {} FROM item_links WHERE source_item_id = $1 AND source_field_key = $2",
        LINK_COLUMNS
    ))
    .bind(source_id)
    .bind(field_key)
    .fetch_optional(&mut *conn)
    .await?;

    if existing.as_ref().map(|l| l.target_item_id) == new_target {
        return Ok(false);
    }

    if let Some(ref old) = existing {
        sqlx::query("DELETE FROM item_links WHERE id = $1")
            .bind(old.id)
            .execute(&mut *conn)
            .await?;
    }

    match (existing, new_target) {
        (Some(old), None) => {
            insert_audit(
                conn,
                actor,
                source_id,
                "REMOVE_LINK",
                Some(field_key),
                Some(serde_json::json!(old.target_item_id.to_string())),
                None,
                now,
            )
            .await?;
        }
        (old, Some(target_id)) => {
            create_link(&mut *conn, pool, source_id, field_key, target_id, fields).await?;
            let action = if old.is_some() {
                "UPDATE_FIELD"
            } else {
                "ADD_LINK"
            };
            insert_audit(
                conn,
                actor,
                source_id,
                action,
                Some(field_key),
                old.map(|o| serde_json::json!(o.target_item_id.to_string())),
                Some(serde_json::json!(target_id.to_string())),
                now,
            )
            .await?;
        }
        (None, None) => {}
    }

    Ok(true)
}

/// Field keys of `item_id`'s outbound links that are flagged suspect, sorted.
pub async fn suspect_fields(conn: &mut PgConnection, item_id: Uuid) -> AppResult<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT source_field_key FROM item_links WHERE source_item_id = $1 AND is_suspect = true ORDER BY source_field_key",
    )
    .bind(item_id)
    .fetch_all(conn)
    .await?)
}

/// An outbound link that was pinned on release.
pub struct PinnedLink {
    pub link_id: Uuid,
    pub field_key: String,
    pub target_item_id: Uuid,
    pub pinned_target_revision: String,
}

impl PinnedLink {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "link_id": self.link_id,
            "field_key": self.field_key,
            "target_item_id": self.target_item_id,
            "pinned_target_revision": self.pinned_target_revision
        })
    }
}

/// Pin every outbound link of `item_id` to the target revision it currently
/// points at.
pub async fn pin_outbound_links(
    conn: &mut PgConnection,
    item_id: Uuid,
) -> AppResult<Vec<PinnedLink>> {
    let rows: Vec<(Uuid, String, Uuid, String)> = sqlx::query_as(
        r#"UPDATE item_links il
           SET pinned_target_revision = t.revision
           FROM items t
           WHERE t.id = il.target_item_id AND il.source_item_id = $1
           RETURNING il.id, il.source_field_key, il.target_item_id, t.revision"#,
    )
    .bind(item_id)
    .fetch_all(conn)
    .await?;

    Ok(rows
        .into_iter()
        .map(
            |(link_id, field_key, target_item_id, pinned_target_revision)| PinnedLink {
                link_id,
                field_key,
                target_item_id,
                pinned_target_revision,
            },
        )
        .collect())
}

/// Copy `old_id`'s outbound links onto the new revision `new_id`, unpinned and
/// pointing at each target's latest revision. If the target moved past the
/// revision the link pointed at, the copy is suspect (MARK_SUSPECT audit on
/// `new_id`) so the engineer reviews it before release.
pub async fn copy_links_to_revision(
    conn: &mut PgConnection,
    actor: &Actor,
    old_id: Uuid,
    new_id: Uuid,
    now: DateTime<Utc>,
) -> AppResult<()> {
    let outbound = sqlx::query_as::<_, ItemLink>(&format!(
        "SELECT {} FROM item_links WHERE source_item_id = $1",
        LINK_COLUMNS
    ))
    .bind(old_id)
    .fetch_all(&mut *conn)
    .await?;

    for link in outbound {
        let latest_target: Uuid = sqlx::query_scalar(
            r#"SELECT l.id FROM items l
               JOIN items t ON t.item_type_id = l.item_type_id AND t.item_code = l.item_code
               WHERE t.id = $1 AND l.is_latest = true"#,
        )
        .bind(link.target_item_id)
        .fetch_one(&mut *conn)
        .await?;
        let is_suspect = link.is_suspect || latest_target != link.target_item_id;

        sqlx::query(
            r#"INSERT INTO item_links (id, source_item_id, source_field_key, target_item_id,
                                       pinned_target_revision, is_suspect, metadata, created_at)
               VALUES ($1, $2, $3, $4, NULL, $5, $6, $7)"#,
        )
        .bind(Uuid::now_v7())
        .bind(new_id)
        .bind(&link.source_field_key)
        .bind(latest_target)
        .bind(is_suspect)
        .bind(&link.metadata)
        .bind(now)
        .execute(&mut *conn)
        .await?;

        if is_suspect && !link.is_suspect {
            insert_audit(
                &mut *conn,
                actor,
                new_id,
                "MARK_SUSPECT",
                Some(&link.source_field_key),
                None,
                Some(serde_json::json!({ "target_item_id": latest_target.to_string(), "reason": "target_revised_since_pin" })),
                now,
            )
            .await?;
        }
    }

    Ok(())
}

/// After `old_target_id` is superseded by `new_target_id`, move every
/// unpinned inbound link to the new revision and flag it suspect, with a
/// MARK_SUSPECT audit row on the source item and a LINK_MARKED_SUSPECT
/// outbox event per link. Returns how many links were flagged.
pub async fn propagate_suspects(
    conn: &mut PgConnection,
    actor: &Actor,
    old_target_id: Uuid,
    new_target_id: Uuid,
    now: DateTime<Utc>,
) -> AppResult<usize> {
    let moved: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        r#"UPDATE item_links SET target_item_id = $1, is_suspect = true
           WHERE target_item_id = $2 AND pinned_target_revision IS NULL
           RETURNING id, source_item_id, source_field_key"#,
    )
    .bind(new_target_id)
    .bind(old_target_id)
    .fetch_all(&mut *conn)
    .await?;

    for (link_id, source_id, field_key) in &moved {
        insert_audit(
            &mut *conn,
            actor,
            *source_id,
            "MARK_SUSPECT",
            Some(field_key),
            None,
            Some(serde_json::json!({ "target_item_id": new_target_id.to_string(), "reason": "target_revised" })),
            now,
        )
        .await?;
        insert_outbox(
            &mut *conn,
            "item_link",
            *link_id,
            "LINK_MARKED_SUSPECT",
            serde_json::json!({ "source_item_id": source_id, "field_key": field_key, "target_item_id": new_target_id }),
        )
        .await?;
    }

    Ok(moved.len())
}

/// Clear the suspect flag on a link, with a CLEAR_SUSPECT audit row on its
/// source item. 404 if the link does not exist.
pub async fn clear_suspect(
    conn: &mut PgConnection,
    actor: &Actor,
    link_id: Uuid,
    now: DateTime<Utc>,
) -> AppResult<()> {
    let link = sqlx::query_as::<_, ItemLink>(&format!(
        "SELECT {} FROM item_links WHERE id = $1",
        LINK_COLUMNS
    ))
    .bind(link_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| AppError::NotFound("Link not found".to_string()))?;

    sqlx::query("UPDATE item_links SET is_suspect = false WHERE id = $1")
        .bind(link_id)
        .execute(&mut *conn)
        .await?;

    insert_audit(
        conn,
        actor,
        link.source_item_id,
        "CLEAR_SUSPECT",
        Some(&link.source_field_key),
        None,
        None,
        now,
    )
    .await
}

type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

async fn fields_for_type(pool: &PgPool, item_type_id: Uuid) -> AppResult<Vec<FieldDefinition>> {
    Ok(sqlx::query_as::<_, FieldDefinition>(
        r#"SELECT id, item_type_id, name, key, data_type, config, is_required, display_order
           FROM field_definitions WHERE item_type_id = $1 ORDER BY display_order, name"#,
    )
    .bind(item_type_id)
    .fetch_all(pool)
    .await?)
}

/// Resolve lookup fields by following each lookup's record_link to the
/// linked revision. Chained lookups recurse; table-level lookup cycles are
/// rejected when fields are created, and depth is capped as a backstop.
pub fn compute_lookups<'a>(
    pool: &'a PgPool,
    item: &'a Item,
    fields: &'a [FieldDefinition],
    depth: usize,
) -> BoxFuture<'a, AppResult<serde_json::Map<String, serde_json::Value>>> {
    Box::pin(async move {
        let mut lookups = serde_json::Map::new();
        let lookup_fields: Vec<&FieldDefinition> =
            fields.iter().filter(|f| f.data_type == "lookup").collect();
        if lookup_fields.is_empty() || depth > 8 {
            return Ok(lookups);
        }

        for field in lookup_fields {
            let link_key = field
                .config
                .get("link_field_key")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let target_key = field
                .config
                .get("target_field_key")
                .and_then(|v| v.as_str())
                .unwrap_or_default();

            let target = sqlx::query_as::<_, Item>(&format!(
                "SELECT {} FROM items WHERE id = (SELECT target_item_id FROM item_links WHERE source_item_id = $1 AND source_field_key = $2)",
                ITEM_COLUMNS
            ))
            .bind(item.id)
            .bind(link_key)
            .fetch_optional(pool)
            .await?;

            let value = match target {
                None => serde_json::Value::Null,
                Some(target) => {
                    let target_fields = fields_for_type(pool, target.item_type_id).await?;
                    let is_lookup = target_fields
                        .iter()
                        .any(|f| f.key == target_key && f.data_type == "lookup");
                    if is_lookup {
                        compute_lookups(pool, &target, &target_fields, depth + 1)
                            .await?
                            .remove(target_key)
                            .unwrap_or(serde_json::Value::Null)
                    } else {
                        target
                            .properties
                            .get(target_key)
                            .cloned()
                            .unwrap_or(serde_json::Value::Null)
                    }
                }
            };
            lookups.insert(field.key.clone(), value);
        }
        Ok(lookups)
    })
}
