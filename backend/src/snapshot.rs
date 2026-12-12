//! Record snapshots and the field-by-field diff behind revision compare and
//! baseline compare.
//!
//! A snapshot is a record's stored values plus its links, each link named by
//! the target's code and revision. Revisions are compared live (each revision
//! is its own `items` row); baselines store snapshots, because a Draft is
//! edited in place after the baseline is taken.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::AppResult;
use crate::models::{FieldDefinition, Item};

/// One link target, as it was when the snapshot was taken.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkRef {
    pub target_id: Uuid,
    pub item_code: String,
    pub revision: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub properties: serde_json::Value,
    /// Link field key to its targets, in link order.
    pub links: BTreeMap<String, Vec<LinkRef>>,
}

/// One column that differs between two snapshots. `before`/`after` are the
/// stored value for data columns and an array of `LinkRef` for link columns.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldChange {
    pub key: String,
    pub name: String,
    /// `field` or `link`
    pub kind: String,
    pub before: serde_json::Value,
    pub after: serde_json::Value,
}

/// Snapshots for many records at once, read on the caller's connection so a
/// baseline sees the same state it commits with.
pub async fn load_snapshots(
    conn: &mut PgConnection,
    items: &[Item],
) -> AppResult<HashMap<Uuid, Snapshot>> {
    let mut out: HashMap<Uuid, Snapshot> = items
        .iter()
        .map(|i| {
            (
                i.id,
                Snapshot {
                    properties: i.properties.clone(),
                    links: BTreeMap::new(),
                },
            )
        })
        .collect();
    if items.is_empty() {
        return Ok(out);
    }
    let ids: Vec<Uuid> = items.iter().map(|i| i.id).collect();

    let rows: Vec<(Uuid, String, Uuid, String, String, serde_json::Value, Uuid)> = sqlx::query_as(
        r#"SELECT l.source_item_id, l.source_field_key, t.id, t.item_code, t.revision,
                      t.properties, t.item_type_id
               FROM item_links l
               JOIN items t ON t.id = l.target_item_id
               WHERE l.source_item_id = ANY($1)
               ORDER BY l.source_item_id, l.source_field_key, l.position, l.created_at"#,
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;

    let type_ids: Vec<Uuid> = rows.iter().map(|r| r.6).collect();
    let label_keys = label_keys(conn, &type_ids).await?;

    for (source, field_key, target_id, code, revision, props, type_id) in rows {
        let label = label_keys
            .get(&type_id)
            .into_iter()
            .flatten()
            .find_map(|k| props.get(k).and_then(|v| v.as_str()).map(str::to_string))
            .unwrap_or_else(|| code.clone());
        if let Some(snap) = out.get_mut(&source) {
            snap.links.entry(field_key).or_default().push(LinkRef {
                target_id,
                item_code: code,
                revision,
                label,
            });
        }
    }
    Ok(out)
}

/// Per table, the property keys tried in order for a record's label: the
/// table's label field, then its text fields (same rule as `get_item_label`).
async fn label_keys(
    conn: &mut PgConnection,
    type_ids: &[Uuid],
) -> AppResult<HashMap<Uuid, Vec<String>>> {
    if type_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(Uuid, Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT t.id, t.label_field_key, f.key
           FROM item_types t
           LEFT JOIN field_definitions f ON f.item_type_id = t.id AND f.data_type = 'text'
           WHERE t.id = ANY($1)
           ORDER BY t.id, f.display_order, f.name"#,
    )
    .bind(type_ids)
    .fetch_all(conn)
    .await?;
    let mut out: HashMap<Uuid, Vec<String>> = HashMap::new();
    for (type_id, label_key, text_key) in rows {
        let keys = out.entry(type_id).or_insert_with(|| {
            label_key.into_iter().collect() // label field first
        });
        if let Some(k) = text_key {
            keys.push(k);
        }
    }
    Ok(out)
}

/// The record's label as the grid shows it: label field, first text field, or code.
pub fn label_for(item: &Item, fields: &[FieldDefinition], label_field_key: Option<&str>) -> String {
    label_field_key
        .into_iter()
        .chain(
            fields
                .iter()
                .filter(|f| f.data_type == "text")
                .map(|f| f.key.as_str()),
        )
        .find_map(|k| item.properties.get(k).and_then(|v| v.as_str()))
        .map(str::to_string)
        .unwrap_or_else(|| item.item_code.clone())
}

fn is_blank(v: Option<&serde_json::Value>) -> bool {
    matches!(v, None | Some(serde_json::Value::Null))
        || v.and_then(|v| v.as_str()).is_some_and(|s| s.is_empty())
}

fn same_value(a: Option<&serde_json::Value>, b: Option<&serde_json::Value>) -> bool {
    if is_blank(a) && is_blank(b) {
        return true;
    }
    match (a, b) {
        (Some(a), Some(b)) => match (a.as_f64(), b.as_f64()) {
            // 5 and 5.0 are the same number
            (Some(x), Some(y)) => x == y,
            _ => a == b,
        },
        _ => false,
    }
}

/// The columns that differ from `before` to `after`, in the table's column
/// order. Lookups are computed, so they are not compared. Values left over
/// from a deleted column are compared under their raw key, after the rest.
pub fn diff(fields: &[FieldDefinition], before: &Snapshot, after: &Snapshot) -> Vec<FieldChange> {
    let mut changes = Vec::new();
    let empty = serde_json::Map::new();
    let before_props = before.properties.as_object().unwrap_or(&empty);
    let after_props = after.properties.as_object().unwrap_or(&empty);

    for field in fields {
        match field.data_type.as_str() {
            "lookup" | "formula" => {}
            "record_link" => {
                let no_links = Vec::new();
                let b = before.links.get(&field.key).unwrap_or(&no_links);
                let a = after.links.get(&field.key).unwrap_or(&no_links);
                let ids = |l: &Vec<LinkRef>| l.iter().map(|r| r.target_id).collect::<Vec<_>>();
                if ids(b) != ids(a) {
                    changes.push(FieldChange {
                        key: field.key.clone(),
                        name: field.name.clone(),
                        kind: "link".into(),
                        before: serde_json::to_value(b).unwrap_or_default(),
                        after: serde_json::to_value(a).unwrap_or_default(),
                    });
                }
            }
            _ => {
                let (b, a) = (before_props.get(&field.key), after_props.get(&field.key));
                if !same_value(b, a) {
                    changes.push(FieldChange {
                        key: field.key.clone(),
                        name: field.name.clone(),
                        kind: "field".into(),
                        before: b.cloned().unwrap_or(serde_json::Value::Null),
                        after: a.cloned().unwrap_or(serde_json::Value::Null),
                    });
                }
            }
        }
    }

    // Keys no column describes any more (the column was deleted)
    let known: std::collections::HashSet<&str> = fields.iter().map(|f| f.key.as_str()).collect();
    let mut orphans: Vec<&String> = before_props
        .keys()
        .chain(after_props.keys())
        .filter(|k| !known.contains(k.as_str()))
        .collect();
    orphans.sort();
    orphans.dedup();
    for key in orphans {
        let (b, a) = (before_props.get(key), after_props.get(key));
        if !same_value(b, a) {
            changes.push(FieldChange {
                key: key.clone(),
                name: key.clone(),
                kind: "field".into(),
                before: b.cloned().unwrap_or(serde_json::Value::Null),
                after: a.cloned().unwrap_or(serde_json::Value::Null),
            });
        }
    }
    changes
}
