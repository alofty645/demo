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
use crate::models::{FieldDefinition, Item, ItemLink, FIELD_COLUMNS, ITEM_COLUMNS, LINK_COLUMNS};

fn validation_error(field_key: &str, message: &str) -> AppError {
    AppError::field(field_key, message.to_string())
}

/// Parse a link target id string supplied by the client.
pub fn parse_target_id(field_key: &str, target_id_str: &str) -> AppResult<Uuid> {
    Uuid::parse_str(target_id_str).map_err(|_| validation_error(field_key, "Invalid UUID"))
}

/// Whether a `record_link` field may hold several targets.
pub fn allows_multiple(field: &FieldDefinition) -> bool {
    field
        .config
        .get("allow_multiple")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Find the `record_link` field a `links` payload key refers to.
pub fn link_field<'a>(
    fields: &'a [FieldDefinition],
    field_key: &str,
) -> AppResult<&'a FieldDefinition> {
    fields
        .iter()
        .find(|f| f.key == field_key && f.data_type == "record_link")
        .ok_or_else(|| validation_error(field_key, "Not a record_link field"))
}

/// Parse one entry of a `links` payload into the ordered target list.
/// Null clears the field. A single-record field takes one UUID string; a
/// multi-record field takes an array of UUID strings (a bare string is
/// accepted as a one-element list). The same target twice is rejected.
pub fn parse_link_targets(
    field: &FieldDefinition,
    value: &serde_json::Value,
) -> AppResult<Vec<Uuid>> {
    let key = field.key.as_str();
    match value {
        serde_json::Value::Null => Ok(Vec::new()),
        serde_json::Value::String(s) => Ok(vec![parse_target_id(key, s)?]),
        serde_json::Value::Array(values) => {
            if !allows_multiple(field) {
                return Err(validation_error(
                    key,
                    "This column holds one record; send a single ID, not a list",
                ));
            }
            let mut targets = Vec::with_capacity(values.len());
            for v in values {
                let s = v
                    .as_str()
                    .ok_or_else(|| validation_error(key, "Must be a list of record IDs"))?;
                let id = parse_target_id(key, s)?;
                if targets.contains(&id) {
                    return Err(validation_error(key, "The same record is linked twice"));
                }
                targets.push(id);
            }
            Ok(targets)
        }
        _ => Err(validation_error(
            key,
            if allows_multiple(field) {
                "Must be a list of record IDs or null"
            } else {
                "Must be a UUID string or null"
            },
        )),
    }
}

/// Check that `target_id` may be linked from `field`: it exists, is of the
/// field's configured table, and is the latest revision.
async fn check_link_target(
    conn: &mut PgConnection,
    field: &FieldDefinition,
    target_id: Uuid,
) -> AppResult<()> {
    let field_key = field.key.as_str();
    let target_type_id = field
        .config
        .get("target_item_type_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| validation_error(field_key, "Invalid field configuration"))?;

    let target =
        sqlx::query_as::<_, Item>(&format!("SELECT {} FROM items WHERE id = $1", ITEM_COLUMNS))
            .bind(target_id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(|| validation_error(field_key, "Linked record not found"))?;

    if target.item_type_id != target_type_id {
        return Err(validation_error(
            field_key,
            "Linked record is not in this column's table",
        ));
    }
    if !target.is_latest {
        return Err(validation_error(
            field_key,
            "Target must be the latest revision",
        ));
    }
    Ok(())
}

/// Replace the targets of `source_id`'s `field` link with `targets`, in
/// order, and return whether anything changed. Each added target writes an
/// ADD_LINK audit row and each removed one a REMOVE_LINK row; on a
/// single-record field a swap is one UPDATE_FIELD row with old and new IDs.
/// Kept links keep their pin and suspect flag; only their position moves.
#[allow(clippy::too_many_arguments)]
pub async fn create_links_for_field(
    conn: &mut PgConnection,
    actor: &Actor,
    source_id: Uuid,
    field: &FieldDefinition,
    targets: &[Uuid],
    now: DateTime<Utc>,
) -> AppResult<bool> {
    let field_key = field.key.as_str();
    if targets.len() > 1 && !allows_multiple(field) {
        return Err(validation_error(
            field_key,
            "This column holds one record; send a single ID, not a list",
        ));
    }

    let existing = sqlx::query_as::<_, ItemLink>(&format!(
        "SELECT {} FROM item_links WHERE source_item_id = $1 AND source_field_key = $2 ORDER BY position",
        LINK_COLUMNS
    ))
    .bind(source_id)
    .bind(field_key)
    .fetch_all(&mut *conn)
    .await?;

    let existing_targets: Vec<Uuid> = existing.iter().map(|l| l.target_item_id).collect();
    if existing_targets == targets {
        return Ok(false);
    }

    let added: Vec<Uuid> = targets
        .iter()
        .copied()
        .filter(|t| !existing_targets.contains(t))
        .collect();
    for target_id in &added {
        check_link_target(&mut *conn, field, *target_id).await?;
    }

    let removed: Vec<&ItemLink> = existing
        .iter()
        .filter(|l| !targets.contains(&l.target_item_id))
        .collect();
    for link in &removed {
        sqlx::query("DELETE FROM item_links WHERE id = $1")
            .bind(link.id)
            .execute(&mut *conn)
            .await?;
    }

    for (position, target_id) in targets.iter().enumerate() {
        if added.contains(target_id) {
            sqlx::query(
                r#"INSERT INTO item_links (id, source_item_id, source_field_key, target_item_id, position)
                   VALUES ($1, $2, $3, $4, $5)"#,
            )
            .bind(Uuid::now_v7())
            .bind(source_id)
            .bind(field_key)
            .bind(target_id)
            .bind(position as i32)
            .execute(&mut *conn)
            .await?;
        } else {
            sqlx::query(
                "UPDATE item_links SET position = $1 WHERE source_item_id = $2 AND source_field_key = $3 AND target_item_id = $4",
            )
            .bind(position as i32)
            .bind(source_id)
            .bind(field_key)
            .bind(target_id)
            .execute(&mut *conn)
            .await?;
        }
    }

    let id_json = |id: Uuid| serde_json::json!(id.to_string());
    if !allows_multiple(field) && removed.len() == 1 && added.len() == 1 {
        insert_audit(
            &mut *conn,
            actor,
            source_id,
            "UPDATE_FIELD",
            Some(field_key),
            Some(id_json(removed[0].target_item_id)),
            Some(id_json(added[0])),
            now,
        )
        .await?;
        return Ok(true);
    }
    for link in &removed {
        insert_audit(
            &mut *conn,
            actor,
            source_id,
            "REMOVE_LINK",
            Some(field_key),
            Some(id_json(link.target_item_id)),
            None,
            now,
        )
        .await?;
    }
    for target_id in &added {
        insert_audit(
            &mut *conn,
            actor,
            source_id,
            "ADD_LINK",
            Some(field_key),
            None,
            Some(id_json(*target_id)),
            now,
        )
        .await?;
    }

    Ok(true)
}

/// Field keys of `item_id`'s outbound links that are flagged suspect, sorted.
pub async fn suspect_fields(conn: &mut PgConnection, item_id: Uuid) -> AppResult<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT source_field_key FROM item_links WHERE source_item_id = $1 AND is_suspect = true ORDER BY source_field_key",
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
                                       pinned_target_revision, is_suspect, metadata, created_at, position)
               VALUES ($1, $2, $3, $4, NULL, $5, $6, $7, $8)
               ON CONFLICT (source_item_id, source_field_key, target_item_id) DO NOTHING"#,
        )
        .bind(Uuid::now_v7())
        .bind(new_id)
        .bind(&link.source_field_key)
        .bind(latest_target)
        .bind(is_suspect)
        .bind(&link.metadata)
        .bind(now)
        .bind(link.position)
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
) -> AppResult<Vec<Uuid>> {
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

    Ok(moved.iter().map(|(_, source_id, _)| *source_id).collect())
}

/// After a record that other records link to changed outside the app (a
/// Windchill object got a new revision or state), flag every link to it from a
/// current record suspect, whether pinned or not: the pin says which revision
/// the link meant, and the engineer decides whether the change matters.
/// `change` is kept in the link's metadata (`windchill_change`) until the flag
/// is cleared. Writes a MARK_SUSPECT audit row on each source record and a
/// LINK_MARKED_SUSPECT outbox event per link. Returns (link id, source id).
pub async fn mark_suspect_for_external_change(
    conn: &mut PgConnection,
    actor: &Actor,
    target_id: Uuid,
    change: &serde_json::Value,
    now: DateTime<Utc>,
) -> AppResult<Vec<(Uuid, Uuid)>> {
    let flagged: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        r#"UPDATE item_links l
           SET is_suspect = true,
               metadata = l.metadata || jsonb_build_object('windchill_change', $2::jsonb)
           FROM items s
           WHERE l.target_item_id = $1 AND s.id = l.source_item_id
             AND s.is_latest AND s.lifecycle_state <> 'Obsolete'
           RETURNING l.id, l.source_item_id, l.source_field_key"#,
    )
    .bind(target_id)
    .bind(change)
    .fetch_all(&mut *conn)
    .await?;

    for (link_id, source_id, field_key) in &flagged {
        insert_audit(
            &mut *conn,
            actor,
            *source_id,
            "MARK_SUSPECT",
            Some(field_key),
            None,
            Some(serde_json::json!({
                "target_item_id": target_id.to_string(),
                "reason": "windchill_changed",
                "windchill_change": change,
            })),
            now,
        )
        .await?;
        insert_outbox(
            &mut *conn,
            "item_link",
            *link_id,
            "LINK_MARKED_SUSPECT",
            serde_json::json!({
                "source_item_id": source_id,
                "field_key": field_key,
                "target_item_id": target_id,
                "reason": "windchill_changed",
            }),
        )
        .await?;
    }
    Ok(flagged
        .into_iter()
        .map(|(link, source, _)| (link, source))
        .collect())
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
        "SELECT {} FROM item_links WHERE id = $1 FOR UPDATE",
        LINK_COLUMNS
    ))
    .bind(link_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| AppError::NotFound("Link not found".to_string()))?;

    // Already clear (a double click, or someone else got there first): nothing
    // changed, so nothing goes in the audit trail.
    if !link.is_suspect {
        return Ok(());
    }

    sqlx::query(
        "UPDATE item_links SET is_suspect = false, metadata = metadata - 'windchill_change' WHERE id = $1",
    )
    .bind(link_id)
    .execute(&mut *conn)
    .await?;

    insert_audit(
        &mut *conn,
        actor,
        link.source_item_id,
        "CLEAR_SUSPECT",
        Some(&link.source_field_key),
        None,
        None,
        now,
    )
    .await?;
    insert_outbox(
        conn,
        "item_link",
        link_id,
        "LINK_SUSPECT_CLEARED",
        serde_json::json!({
            "source_item_id": link.source_item_id,
            "field_key": link.source_field_key,
            "target_item_id": link.target_item_id,
        }),
    )
    .await
}

type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

async fn fields_for_type(pool: &PgPool, item_type_id: Uuid) -> AppResult<Vec<FieldDefinition>> {
    Ok(sqlx::query_as::<_, FieldDefinition>(&format!(
        "SELECT {} FROM field_definitions WHERE item_type_id = $1 ORDER BY display_order, name",
        FIELD_COLUMNS
    ))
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

            let targets = sqlx::query_as::<_, Item>(&format!(
                "SELECT {} FROM items i JOIN item_links l ON l.target_item_id = i.id \
                 WHERE l.source_item_id = $1 AND l.source_field_key = $2 ORDER BY l.position",
                ITEM_COLUMNS
                    .split(", ")
                    .map(|c| format!("i.{}", c.trim()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
            .bind(item.id)
            .bind(link_key)
            .fetch_all(pool)
            .await?;

            let multi = fields
                .iter()
                .find(|f| f.key == link_key)
                .map(allows_multiple)
                .unwrap_or(false);

            let mut values = Vec::with_capacity(targets.len());
            for target in &targets {
                values.push(lookup_value(pool, target, target_key, depth).await?);
            }

            let aggregate = field
                .config
                .get("aggregate")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let value = if !aggregate.is_empty() {
                rollup(aggregate, &values)
            } else if multi {
                let parts: Vec<String> = values.iter().filter_map(display_text).collect();
                if parts.is_empty() {
                    serde_json::Value::Null
                } else {
                    serde_json::Value::String(parts.join(", "))
                }
            } else {
                values.into_iter().next().unwrap_or(serde_json::Value::Null)
            };
            lookups.insert(field.key.clone(), value);
        }
        Ok(lookups)
    })
}

/// Summaries a rollup (a lookup with `aggregate`) can take over the linked records.
pub const AGGREGATES: [&str; 5] = ["sum", "avg", "min", "max", "count"];

/// A number (or `{ value, unit }`) read from a property, lookup or formula value.
fn numeric(value: &serde_json::Value) -> Option<(f64, Option<String>)> {
    match value {
        serde_json::Value::Number(n) => n.as_f64().map(|f| (f, None)),
        serde_json::Value::Object(o) => o.get("value").and_then(|v| v.as_f64()).map(|f| {
            (
                f,
                o.get("unit").and_then(|u| u.as_str()).map(str::to_string),
            )
        }),
        _ => None,
    }
}

/// Roll the linked records' values up into one: `count` counts non-blank
/// values; `sum`/`avg`/`min`/`max` use the numeric ones, keep their shared
/// unit, and are blank when there are none.
pub fn rollup(aggregate: &str, values: &[serde_json::Value]) -> serde_json::Value {
    if aggregate == "count" {
        let n = values
            .iter()
            .filter(|v| match v {
                serde_json::Value::Null => false,
                serde_json::Value::String(s) => !s.trim().is_empty(),
                _ => true,
            })
            .count();
        return serde_json::json!(n);
    }
    let nums: Vec<(f64, Option<String>)> = values.iter().filter_map(numeric).collect();
    if nums.is_empty() {
        return serde_json::Value::Null;
    }
    let xs = nums.iter().map(|(f, _)| *f);
    let result = match aggregate {
        "sum" => xs.sum::<f64>(),
        "avg" => xs.sum::<f64>() / nums.len() as f64,
        "min" => xs.fold(f64::INFINITY, f64::min),
        "max" => xs.fold(f64::NEG_INFINITY, f64::max),
        _ => return serde_json::Value::Null,
    };
    // Trim floating-point noise (0.1 + 0.2)
    let result = (result * 1e9).round() / 1e9;
    let unit = nums[0].1.clone();
    match unit {
        Some(u) if nums.iter().all(|(_, x)| x.as_deref() == Some(u.as_str())) => {
            serde_json::json!({ "value": result, "unit": u })
        }
        _ => serde_json::json!(result),
    }
}

/// The value of `target_key` on one linked record, following chained lookups.
async fn lookup_value(
    pool: &PgPool,
    target: &Item,
    target_key: &str,
    depth: usize,
) -> AppResult<serde_json::Value> {
    let target_fields = fields_for_type(pool, target.item_type_id).await?;
    let is_lookup = target_fields
        .iter()
        .any(|f| f.key == target_key && f.data_type == "lookup");
    if target_fields
        .iter()
        .any(|f| f.key == target_key && f.data_type == "formula")
    {
        // A calculated column on the linked record
        return Ok(
            crate::formula::compute_all(&target_fields, &target.properties)
                .remove(target_key)
                .unwrap_or(serde_json::Value::Null),
        );
    }
    if is_lookup {
        Ok(compute_lookups(pool, target, &target_fields, depth + 1)
            .await?
            .remove(target_key)
            .unwrap_or(serde_json::Value::Null))
    } else {
        Ok(target
            .properties
            .get(target_key)
            .cloned()
            .unwrap_or(serde_json::Value::Null))
    }
}

/// Plain text for one looked-up value, used to join values through a
/// multi-record link. Null contributes nothing.
fn display_text(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(format_number(n)),
        serde_json::Value::Bool(b) => Some(if *b { "Yes" } else { "No" }.to_string()),
        serde_json::Value::Object(o) => match (o.get("value"), o.get("unit")) {
            (Some(serde_json::Value::Number(n)), Some(serde_json::Value::String(u))) => {
                Some(format!("{} {}", format_number(n), u))
            }
            _ => Some(value.to_string()),
        },
        serde_json::Value::Array(_) => Some(value.to_string()),
    }
}

fn format_number(n: &serde_json::Number) -> String {
    match n.as_f64() {
        Some(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
        _ => n.to_string(),
    }
}
