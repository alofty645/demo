//! The read-only records that mirror Windchill objects, and what happens when
//! Windchill reports a change to one.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use super::{
    ensure_tables, table_for_kind, ObjectKind, WcObject, WindchillClient, SUSPECT_COLUMNS,
};
use crate::actor::Actor;
use crate::approvals;
use crate::audit::{insert_audit, insert_outbox};
use crate::error::{AppError, AppResult};
use crate::graph_engine;
use crate::models::{Item, ITEM_COLUMNS};
use crate::routes::items::hydrate::build_search_text;

/// What writing one Windchill object into its mirrored record did.
#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct MirrorUpdate {
    pub item_id: Uuid,
    pub created: bool,
    /// (column key, old value, new value) for each column Windchill changed
    pub changes: Vec<(String, Value, Value)>,
    /// Links flagged suspect because the revision or state moved
    pub flagged_links: usize,
}

/// Finds the object with this number in Windchill and makes sure its mirrored
/// record exists and is current. 404 if Windchill has no such object.
pub async fn resolve(
    pool: &PgPool,
    wc: &WindchillClient,
    kind: ObjectKind,
    number: &str,
) -> AppResult<(MirrorUpdate, WcObject)> {
    if !super::client::valid_number(number) {
        return Err(AppError::field(
            "number",
            "Use the Windchill number: letters, digits, - _ . / and spaces, up to 64 characters",
        ));
    }
    // A number already mirrored matches however it is typed (as link cells do)
    let type_id = mirror_table_id(pool, kind).await?;
    let known: Option<String> = sqlx::query_scalar(
        "SELECT item_code FROM items WHERE item_type_id = $1 AND is_latest AND lower(item_code) = lower($2)",
    )
    .bind(type_id)
    .bind(number.trim())
    .fetch_optional(pool)
    .await?;
    let number = known.as_deref().unwrap_or(number);
    let object = wc.get_by_number(kind, number).await?.ok_or_else(|| {
        AppError::NotFound(format!(
            "Windchill has no {} numbered {}",
            kind.noun(),
            number.trim()
        ))
    })?;
    let update = upsert(pool, wc, type_id, &object, Utc::now()).await?;
    Ok((update, object))
}

/// The id of a kind's Windchill table, creating the tables if needed.
pub async fn mirror_table_id(pool: &PgPool, kind: ObjectKind) -> AppResult<Uuid> {
    if let Some(t) = table_for_kind(pool, kind).await? {
        return Ok(t.id);
    }
    ensure_tables(pool).await?;
    table_for_kind(pool, kind)
        .await?
        .map(|t| t.id)
        .ok_or_else(|| {
            AppError::Conflict(format!(
                "The Windchill {} table couldn't be created: another table already uses its name",
                kind.noun()
            ))
        })
}

/// Writes `object` into its mirrored record in one transaction: creates the
/// record, or updates the columns Windchill changed (UPDATE_FIELD audit rows
/// by "Windchill sync"). A new revision or state flags every link to it
/// suspect and tells whoever created the linking record.
pub async fn upsert(
    pool: &PgPool,
    wc: &WindchillClient,
    type_id: Uuid,
    object: &WcObject,
    now: DateTime<Utc>,
) -> AppResult<MirrorUpdate> {
    let actor = Actor::windchill_sync();
    let props = object.properties();
    let url = (!object.id.is_empty()).then(|| wc.config.object_page(&object.id));
    let external_id = (!object.id.is_empty()).then(|| object.id.clone());
    let mut tx = pool.begin().await?;

    let existing = sqlx::query_as::<_, Item>(&format!(
        "SELECT {} FROM items WHERE item_type_id = $1 AND item_code = $2 AND is_latest FOR UPDATE",
        ITEM_COLUMNS
    ))
    .bind(type_id)
    .bind(&object.number)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(item) = existing else {
        let id = Uuid::now_v7();
        let search_text = build_search_text(&object.number, "A", &props);
        // Another request may mirror the same object at the same moment
        let inserted: Option<Uuid> = sqlx::query_scalar(
            r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest, lifecycle_state,
                                  external_id, external_url, properties, search_text,
                                  created_by, created_by_id, created_at, updated_at)
               VALUES ($1, $2, $3, 'A', true, 'Released', $4, $5, $6, $7, $8, NULL, $9, $9)
               ON CONFLICT DO NOTHING
               RETURNING id"#,
        )
        .bind(id)
        .bind(type_id)
        .bind(&object.number)
        .bind(&external_id)
        .bind(&url)
        .bind(&props)
        .bind(&search_text)
        .bind(&actor.name)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(id) = inserted else {
            tx.rollback().await?;
            let id: Uuid = sqlx::query_scalar(
                "SELECT id FROM items WHERE item_type_id = $1 AND item_code = $2 AND is_latest",
            )
            .bind(type_id)
            .bind(&object.number)
            .fetch_one(pool)
            .await?;
            return Ok(MirrorUpdate {
                item_id: id,
                ..Default::default()
            });
        };
        insert_audit(
            &mut tx,
            &actor,
            id,
            "CREATE",
            None,
            None,
            Some(props.clone()),
            now,
        )
        .await?;
        insert_outbox(
            &mut tx,
            "item",
            id,
            "WINDCHILL_OBJECT_ADDED",
            json!({ "kind": object.kind.key(), "number": object.number, "windchill_id": object.id }),
        )
        .await?;
        tx.commit().await?;
        return Ok(MirrorUpdate {
            item_id: id,
            created: true,
            ..Default::default()
        });
    };

    // Compare only the columns Windchill owns, in column order
    let old = item.properties.as_object().cloned().unwrap_or_default();
    let new = props.as_object().cloned().unwrap_or_default();
    let mut changes = Vec::new();
    for (key, _) in object.kind.columns() {
        let before = old.get(key).cloned().unwrap_or(Value::Null);
        let after = new.get(key).cloned().unwrap_or(Value::Null);
        if before != after {
            changes.push((key.to_string(), before, after));
        }
    }
    let link_moved = item.external_id != external_id || item.external_url != url;
    if changes.is_empty() && !link_moved {
        tx.rollback().await?;
        return Ok(MirrorUpdate {
            item_id: item.id,
            ..Default::default()
        });
    }

    // Keep any keys the table doesn't own (none today), replace the rest
    let mut merged = old.clone();
    for (key, _) in object.kind.columns() {
        match new.get(key) {
            Some(v) => merged.insert(key.to_string(), v.clone()),
            None => merged.remove(key),
        };
    }
    let merged = Value::Object(merged);
    let search_text = build_search_text(&item.item_code, &item.revision, &merged);
    sqlx::query(
        r#"UPDATE items SET properties = $1, search_text = $2, external_id = $3, external_url = $4,
                            updated_at = CASE WHEN $6 THEN $5 ELSE updated_at END
           WHERE id = $7"#,
    )
    .bind(&merged)
    .bind(&search_text)
    .bind(&external_id)
    .bind(&url)
    .bind(now)
    .bind(!changes.is_empty())
    .bind(item.id)
    .execute(&mut *tx)
    .await?;

    for (key, before, after) in &changes {
        let nullable = |v: &Value| (!v.is_null()).then(|| v.clone());
        insert_audit(
            &mut tx,
            &actor,
            item.id,
            "UPDATE_FIELD",
            Some(key),
            nullable(before),
            nullable(after),
            now,
        )
        .await?;
    }

    let mut flagged_links = 0;
    let significant: Vec<&(String, Value, Value)> = changes
        .iter()
        .filter(|(k, _, _)| SUSPECT_COLUMNS.contains(&k.as_str()))
        .collect();
    if !significant.is_empty() {
        let mut change = serde_json::Map::new();
        for (k, before, after) in &significant {
            change.insert(k.clone(), json!({ "from": before, "to": after }));
        }
        let change = json!({
            "number": object.number,
            "kind": object.kind.key(),
            "changes": change,
            "at": now,
        });
        let flagged =
            graph_engine::mark_suspect_for_external_change(&mut tx, &actor, item.id, &change, now)
                .await?;
        flagged_links = flagged.len();

        let summary = significant
            .iter()
            .map(|(k, before, after)| {
                let label = if k == "wc_revision" {
                    "revision"
                } else {
                    "state"
                };
                format!(
                    "{} {} → {}",
                    label,
                    before.as_str().unwrap_or("none"),
                    after.as_str().unwrap_or("none")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let sources: Vec<Uuid> = flagged.iter().map(|(_, source)| *source).collect();
        let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
            "SELECT id, item_code, revision FROM items WHERE id = ANY($1) ORDER BY item_code",
        )
        .bind(&sources)
        .fetch_all(&mut *tx)
        .await?;
        let recipients = crate::owners::owner_recipients(&mut tx, &sources).await?;
        for (source_id, code, rev) in rows {
            let Some(people) = recipients.get(&source_id) else {
                continue;
            };
            approvals::notify(
                &mut tx,
                people,
                approvals::NOTIFY_SUSPECT,
                Some(source_id),
                &format!("{} Rev {} has a suspect link", code, rev),
                Some(&format!(
                    "Windchill {} {} changed ({}). Check it still fits, then clear the suspect flag.",
                    object.kind.noun(),
                    object.number,
                    summary
                )),
                &actor,
                now,
            )
            .await?;
        }
    }

    if !changes.is_empty() {
        insert_outbox(
            &mut tx,
            "item",
            item.id,
            "WINDCHILL_OBJECT_CHANGED",
            json!({
                "kind": object.kind.key(),
                "number": object.number,
                "windchill_id": object.id,
                "changed": changes.iter().map(|(k, _, _)| k.clone()).collect::<Vec<_>>(),
                "flagged_links": flagged_links,
            }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(MirrorUpdate {
        item_id: item.id,
        created: false,
        changes,
        flagged_links,
    })
}
