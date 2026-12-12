use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use sqlx::PgPool;
use uuid::Uuid;
use std::collections::HashMap;

use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::schema_validator;

pub async fn list_items(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
) -> AppResult<Json<Vec<HydratedItem>>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let fields = get_fields_for_type(&pool, item_type.id).await?;

    let items = sqlx::query_as::<_, Item>(
        r#"SELECT id, item_type_id, item_code, revision, is_latest,
                  external_id, external_url, properties, search_text,
                  created_by, created_at, updated_at, lifecycle_state, classification
           FROM items WHERE item_type_id = $1 AND is_latest = true
           ORDER BY item_code"#,
    )
    .bind(item_type.id)
    .fetch_all(&pool)
    .await?;

    let mut result = Vec::new();
    for item in items {
        let hydrated = hydrate_item(&pool, item, &fields, &item_type).await?;
        result.push(hydrated);
    }

    Ok(Json(result))
}

pub async fn get_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<HydratedItemWithType>> {
    let item = sqlx::query_as::<_, Item>(
        r#"SELECT id, item_type_id, item_code, revision, is_latest,
                  external_id, external_url, properties, search_text,
                  created_by, created_at, updated_at, lifecycle_state, classification
           FROM items WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Item not found".to_string()))?;

    let item_type = sqlx::query_as::<_, ItemType>(
        r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                  next_item_number, is_external, external_source, created_at
           FROM item_types WHERE id = $1"#,
    )
    .bind(item.item_type_id)
    .fetch_one(&pool)
    .await?;

    let fields = get_fields_for_type(&pool, item_type.id).await?;

    // Get all revisions for this item_code
    let revisions = sqlx::query_as::<_, RevisionInfo>(
        r#"SELECT id, revision, is_latest, lifecycle_state, created_at
           FROM items WHERE item_type_id = $1 AND item_code = $2
           ORDER BY created_at"#,
    )
    .bind(item.item_type_id)
    .bind(&item.item_code)
    .fetch_all(&pool)
    .await?;

    let hydrated = hydrate_item(&pool, item, &fields, &item_type).await?;

    Ok(Json(HydratedItemWithType {
        item: hydrated,
        item_type: ItemTypeInfo {
            name: item_type.name,
            slug: item_type.slug,
            icon: item_type.icon,
        },
        revisions,
    }))
}

pub async fn create_item(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Json(input): Json<CreateItem>,
) -> AppResult<Json<HydratedItem>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let fields = get_fields_for_type(&pool, item_type.id).await?;

    // Validate properties
    let properties = schema_validator::validate_properties(&input.properties, &fields, true)?;

    let mut tx = pool.begin().await?;

    // Generate item code atomically
    let next_number: i32 = sqlx::query_scalar(
        "UPDATE item_types SET next_item_number = next_item_number + 1 WHERE id = $1 RETURNING next_item_number - 1"
    )
    .bind(item_type.id)
    .fetch_one(&mut *tx)
    .await?;

    let item_code = format!("{}-{:03}", item_type.code_prefix, next_number);

    // Build search text
    let search_text = build_search_text(&item_code, "A", &properties);

    let id = Uuid::now_v7();
    let now = chrono::Utc::now();

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest,
                              properties, search_text, created_by, created_at, updated_at)
           VALUES ($1, $2, $3, 'A', true, $4, $5, 'engineer', $6, $6)"#,
    )
    .bind(id)
    .bind(item_type.id)
    .bind(&item_code)
    .bind(&properties)
    .bind(&search_text)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // Create audit log for creation
    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'CREATE', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(id)
    .bind(&properties)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // Process links
    if let Some(links_obj) = input.links.as_object() {
        for (field_key, target_id_val) in links_obj {
            if let Some(target_id_str) = target_id_val.as_str() {
                let target_id = Uuid::parse_str(target_id_str)
                    .map_err(|_| AppError::Validation(
                        [(field_key.clone(), "Invalid UUID".to_string())].into_iter().collect()
                    ))?;

                create_link_internal(&mut tx, id, field_key, target_id, &fields, &pool).await?;

                // Audit log for link
                let audit_id = Uuid::now_v7();
                sqlx::query(
                    r#"INSERT INTO audit_logs (id, item_id, action, field_key, new_value, changed_by, changed_at)
                       VALUES ($1, $2, 'ADD_LINK', $3, $4, 'engineer', $5)"#,
                )
                .bind(audit_id)
                .bind(id)
                .bind(field_key)
                .bind(serde_json::json!(target_id_str))
                .bind(now)
                .execute(&mut *tx)
                .await?;
            }
        }
    }

    // Create outbox event
    let event_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO outbox_events (id, aggregate_type, aggregate_id, event_type, payload)
           VALUES ($1, 'item', $2, 'ITEM_CREATED', $3)"#,
    )
    .bind(event_id)
    .bind(id)
    .bind(serde_json::json!({ "item_code": item_code, "item_type_id": item_type.id }))
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    // Fetch and hydrate the created item
    let item = sqlx::query_as::<_, Item>(
        r#"SELECT id, item_type_id, item_code, revision, is_latest,
                  external_id, external_url, properties, search_text,
                  created_by, created_at, updated_at, lifecycle_state, classification
           FROM items WHERE id = $1"#,
    )
    .bind(id)
    .fetch_one(&pool)
    .await?;

    let hydrated = hydrate_item(&pool, item, &fields, &item_type).await?;
    Ok(Json(hydrated))
}

const ITEM_COLUMNS: &str = "id, item_type_id, item_code, revision, is_latest, \
     external_id, external_url, properties, search_text, \
     created_by, created_at, updated_at, lifecycle_state, classification";

async fn load_item_for_update(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> AppResult<Item> {
    sqlx::query_as::<_, Item>(&format!("SELECT {} FROM items WHERE id = $1 FOR UPDATE", ITEM_COLUMNS))
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Item not found".to_string()))
}

async fn load_item_type(pool: &PgPool, item_type_id: Uuid) -> AppResult<ItemType> {
    Ok(sqlx::query_as::<_, ItemType>(
        r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                  next_item_number, is_external, external_source, created_at
           FROM item_types WHERE id = $1"#,
    )
    .bind(item_type_id)
    .fetch_one(pool)
    .await?)
}

async fn insert_audit(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    item_id: Uuid,
    action: &str,
    field_key: Option<&str>,
    old_value: Option<serde_json::Value>,
    new_value: Option<serde_json::Value>,
    now: chrono::DateTime<chrono::Utc>,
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
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn insert_outbox(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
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
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn fetch_hydrated(pool: &PgPool, id: Uuid) -> AppResult<HydratedItem> {
    let item = sqlx::query_as::<_, Item>(&format!("SELECT {} FROM items WHERE id = $1", ITEM_COLUMNS))
        .bind(id)
        .fetch_one(pool)
        .await?;
    let item_type = load_item_type(pool, item.item_type_id).await?;
    let fields = get_fields_for_type(pool, item_type.id).await?;
    hydrate_item(pool, item, &fields, &item_type).await
}

/// Edit a Draft item in place. Released and Obsolete items are immutable (409).
pub async fn update_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Json(input): Json<UpdateItem>,
) -> AppResult<Json<HydratedItem>> {
    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;

    if item.lifecycle_state != LIFECYCLE_DRAFT {
        return Err(AppError::Conflict(format!(
            "{} {} is {} and cannot be edited; create a new revision instead",
            item.item_code, item.revision, item.lifecycle_state
        )));
    }

    let fields = get_fields_for_type(&pool, item.item_type_id).await?;
    let now = chrono::Utc::now();
    let mut changed = false;

    // Properties: merge, null clears a key
    let old_props = item.properties.as_object().cloned().unwrap_or_default();
    let mut merged = old_props.clone();
    if let Some(ref props) = input.properties {
        let validated = schema_validator::validate_properties(props, &fields, false)?;
        let validated = validated.as_object().cloned().unwrap_or_default();
        let raw = props.as_object().cloned().unwrap_or_default();

        for key in raw.keys() {
            let old_value = old_props.get(key).cloned();
            let new_value = validated.get(key).cloned();
            if old_value == new_value {
                continue;
            }
            changed = true;
            match &new_value {
                Some(v) => {
                    merged.insert(key.clone(), v.clone());
                }
                None => {
                    merged.remove(key);
                }
            }
            insert_audit(&mut tx, id, "UPDATE_FIELD", Some(key), old_value, new_value, now).await?;
        }
    }
    let new_properties = serde_json::Value::Object(merged);

    // Classification
    let mut classification = item.classification.clone();
    if let Some(new_class) = input.classification.clone() {
        if new_class != item.classification {
            changed = true;
            insert_audit(
                &mut tx,
                id,
                "UPDATE_FIELD",
                Some("classification"),
                item.classification.clone().map(serde_json::Value::String),
                new_class.clone().map(serde_json::Value::String),
                now,
            )
            .await?;
            classification = new_class;
        }
    }

    // Links: null removes, a UUID sets/replaces
    if let Some(links_map) = input.links.as_ref().and_then(|l| l.as_object()) {
        for (field_key, target_val) in links_map {
            let existing = sqlx::query_as::<_, ItemLink>(
                r#"SELECT id, source_item_id, source_field_key, target_item_id,
                          pinned_target_revision, is_suspect, metadata, created_at
                   FROM item_links WHERE source_item_id = $1 AND source_field_key = $2"#,
            )
            .bind(id)
            .bind(field_key)
            .fetch_optional(&mut *tx)
            .await?;

            let new_target = if target_val.is_null() {
                None
            } else {
                let s = target_val.as_str().ok_or_else(|| {
                    AppError::Validation(
                        [(field_key.clone(), "Must be a UUID string or null".to_string())].into_iter().collect(),
                    )
                })?;
                Some(Uuid::parse_str(s).map_err(|_| {
                    AppError::Validation([(field_key.clone(), "Invalid UUID".to_string())].into_iter().collect())
                })?)
            };

            if existing.as_ref().map(|l| l.target_item_id) == new_target {
                continue;
            }
            changed = true;

            if let Some(ref old) = existing {
                sqlx::query("DELETE FROM item_links WHERE id = $1")
                    .bind(old.id)
                    .execute(&mut *tx)
                    .await?;
            }

            match (existing, new_target) {
                (Some(old), None) => {
                    insert_audit(
                        &mut tx,
                        id,
                        "REMOVE_LINK",
                        Some(field_key),
                        Some(serde_json::json!(old.target_item_id.to_string())),
                        None,
                        now,
                    )
                    .await?;
                }
                (old, Some(target_id)) => {
                    create_link_internal(&mut tx, id, field_key, target_id, &fields, &pool).await?;
                    let action = if old.is_some() { "UPDATE_FIELD" } else { "ADD_LINK" };
                    insert_audit(
                        &mut tx,
                        id,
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
        }
    }

    if changed {
        let search_text = build_search_text(&item.item_code, &item.revision, &new_properties);
        sqlx::query(
            "UPDATE items SET properties = $1, search_text = $2, classification = $3, updated_at = $4 WHERE id = $5",
        )
        .bind(&new_properties)
        .bind(&search_text)
        .bind(&classification)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;

        insert_outbox(
            &mut tx,
            "item",
            id,
            "ITEM_UPDATED",
            serde_json::json!({ "item_code": item.item_code, "revision": item.revision }),
        )
        .await?;
    }

    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
}

/// Release a Draft item: pin every outbound link to its target's current
/// revision and freeze the item. Blocked (409) while any outbound link is suspect.
pub async fn release_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<HydratedItem>> {
    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;
    let now = chrono::Utc::now();

    if item.lifecycle_state != LIFECYCLE_DRAFT {
        return Err(AppError::Conflict(format!(
            "{} {} is already {}; only Draft items can be released",
            item.item_code, item.revision, item.lifecycle_state
        )));
    }
    if !item.is_latest {
        return Err(AppError::Conflict("Only the latest revision can be released".to_string()));
    }

    let suspect_fields: Vec<String> = sqlx::query_scalar(
        "SELECT source_field_key FROM item_links WHERE source_item_id = $1 AND is_suspect = true ORDER BY source_field_key",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    if !suspect_fields.is_empty() {
        return Err(AppError::Conflict(format!(
            "Cannot release {} {}: suspect links must be reviewed and cleared first ({})",
            item.item_code,
            item.revision,
            suspect_fields.join(", ")
        )));
    }

    // Pin outbound links to the target revision they currently point at
    let pinned: Vec<(Uuid, String, Uuid, String)> = sqlx::query_as(
        r#"UPDATE item_links il
           SET pinned_target_revision = t.revision
           FROM items t
           WHERE t.id = il.target_item_id AND il.source_item_id = $1
           RETURNING il.id, il.source_field_key, il.target_item_id, t.revision"#,
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;

    // Any previously released revision of this item is superseded
    let superseded: Vec<(Uuid, String)> = sqlx::query_as(
        r#"UPDATE items SET lifecycle_state = 'Obsolete', updated_at = $1
           WHERE item_type_id = $2 AND item_code = $3 AND id <> $4 AND lifecycle_state = 'Released'
           RETURNING id, revision"#,
    )
    .bind(now)
    .bind(item.item_type_id)
    .bind(&item.item_code)
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    for (old_id, old_rev) in &superseded {
        insert_audit(
            &mut tx,
            *old_id,
            "OBSOLETE",
            Some("lifecycle_state"),
            Some(serde_json::json!(LIFECYCLE_RELEASED)),
            Some(serde_json::json!(LIFECYCLE_OBSOLETE)),
            now,
        )
        .await?;
        insert_outbox(
            &mut tx,
            "item",
            *old_id,
            "ITEM_OBSOLETED",
            serde_json::json!({ "item_code": item.item_code, "revision": old_rev, "superseded_by": item.revision }),
        )
        .await?;
    }

    sqlx::query("UPDATE items SET lifecycle_state = 'Released', updated_at = $1 WHERE id = $2")
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;

    insert_audit(
        &mut tx,
        id,
        "RELEASE",
        Some("lifecycle_state"),
        Some(serde_json::json!(LIFECYCLE_DRAFT)),
        Some(serde_json::json!(LIFECYCLE_RELEASED)),
        now,
    )
    .await?;

    let pinned_payload: Vec<serde_json::Value> = pinned
        .iter()
        .map(|(link_id, key, target_id, rev)| {
            serde_json::json!({ "link_id": link_id, "field_key": key, "target_item_id": target_id, "pinned_target_revision": rev })
        })
        .collect();
    insert_outbox(
        &mut tx,
        "item",
        id,
        "ITEM_RELEASED",
        serde_json::json!({ "item_code": item.item_code, "revision": item.revision, "pinned_links": pinned_payload }),
    )
    .await?;

    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
}

/// Create the next Draft revision of a Released item. Unpinned inbound links
/// follow the new revision and become suspect; pinned links stay on the old one.
pub async fn revise_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<HydratedItem>> {
    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;
    let now = chrono::Utc::now();

    if !item.is_latest {
        return Err(AppError::Conflict(format!(
            "{} {} is not the latest revision; revise the latest one instead",
            item.item_code, item.revision
        )));
    }
    if item.lifecycle_state != LIFECYCLE_RELEASED {
        return Err(AppError::Conflict(format!(
            "{} {} is {}; only Released items can be revised",
            item.item_code, item.revision, item.lifecycle_state
        )));
    }

    let new_rev = next_revision(&item.revision);
    let new_id = Uuid::now_v7();
    let search_text = build_search_text(&item.item_code, &new_rev, &item.properties);

    sqlx::query("UPDATE items SET is_latest = false, updated_at = $1 WHERE id = $2")
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest, lifecycle_state,
                              classification, external_id, external_url,
                              properties, search_text, created_by, created_at, updated_at)
           VALUES ($1, $2, $3, $4, true, 'Draft', $5, $6, $7, $8, $9, 'engineer', $10, $10)"#,
    )
    .bind(new_id)
    .bind(item.item_type_id)
    .bind(&item.item_code)
    .bind(&new_rev)
    .bind(&item.classification)
    .bind(&item.external_id)
    .bind(&item.external_url)
    .bind(&item.properties)
    .bind(&search_text)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    insert_audit(
        &mut tx,
        new_id,
        "REVISE",
        Some("revision"),
        Some(serde_json::json!(item.revision)),
        Some(serde_json::json!(new_rev)),
        now,
    )
    .await?;

    // Copy outbound links onto the new Draft, unpinned and pointing at each
    // target's latest revision. If the target moved past the pinned revision,
    // the copied link is suspect so the engineer reviews it before release.
    let outbound = sqlx::query_as::<_, ItemLink>(
        r#"SELECT id, source_item_id, source_field_key, target_item_id,
                  pinned_target_revision, is_suspect, metadata, created_at
           FROM item_links WHERE source_item_id = $1"#,
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;

    for link in outbound {
        let latest_target: Uuid = sqlx::query_scalar(
            r#"SELECT l.id FROM items l
               JOIN items t ON t.item_type_id = l.item_type_id AND t.item_code = l.item_code
               WHERE t.id = $1 AND l.is_latest = true"#,
        )
        .bind(link.target_item_id)
        .fetch_one(&mut *tx)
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
        .execute(&mut *tx)
        .await?;

        if is_suspect && !link.is_suspect {
            insert_audit(
                &mut tx,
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

    // Unpinned inbound links follow the new revision and become suspect
    let moved: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        r#"UPDATE item_links SET target_item_id = $1, is_suspect = true
           WHERE target_item_id = $2 AND pinned_target_revision IS NULL
           RETURNING id, source_item_id, source_field_key"#,
    )
    .bind(new_id)
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;

    for (link_id, source_id, field_key) in &moved {
        insert_audit(
            &mut tx,
            *source_id,
            "MARK_SUSPECT",
            Some(field_key),
            None,
            Some(serde_json::json!({ "target_item_id": new_id.to_string(), "reason": "target_revised" })),
            now,
        )
        .await?;
        insert_outbox(
            &mut tx,
            "item_link",
            *link_id,
            "LINK_MARKED_SUSPECT",
            serde_json::json!({ "source_item_id": source_id, "field_key": field_key, "target_item_id": new_id }),
        )
        .await?;
    }

    insert_outbox(
        &mut tx,
        "item",
        new_id,
        "ITEM_REVISED",
        serde_json::json!({
            "item_code": item.item_code,
            "previous_item_id": id,
            "old_revision": item.revision,
            "new_revision": new_rev,
            "suspect_link_count": moved.len()
        }),
    )
    .await?;

    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, new_id).await?))
}

pub async fn clear_suspect(
    State(pool): State<PgPool>,
    Path(link_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let link = sqlx::query_as::<_, ItemLink>(
        r#"SELECT id, source_item_id, source_field_key, target_item_id,
                  pinned_target_revision, is_suspect, metadata, created_at
           FROM item_links WHERE id = $1"#,
    )
    .bind(link_id)
    .fetch_optional(&pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Link not found".to_string()))?;

    let mut tx = pool.begin().await?;
    let now = chrono::Utc::now();

    sqlx::query("UPDATE item_links SET is_suspect = false WHERE id = $1")
        .bind(link_id)
        .execute(&mut *tx)
        .await?;

    // Audit log
    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, field_key, changed_by, changed_at)
           VALUES ($1, $2, 'CLEAR_SUSPECT', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(link.source_item_id)
    .bind(&link.source_field_key)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn get_item_graph(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<ItemGraph>> {
    let item = sqlx::query_as::<_, Item>(
        r#"SELECT id, item_type_id, item_code, revision, is_latest,
                  external_id, external_url, properties, search_text,
                  created_by, created_at, updated_at, lifecycle_state, classification
           FROM items WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Item not found".to_string()))?;

    // Get outbound links
    let outbound_links = sqlx::query_as::<_, ItemLink>(
        r#"SELECT id, source_item_id, source_field_key, target_item_id,
                  pinned_target_revision, is_suspect, metadata, created_at
           FROM item_links WHERE source_item_id = $1"#,
    )
    .bind(id)
    .fetch_all(&pool)
    .await?;

    let mut outbound = Vec::new();
    for link in outbound_links {
        let target = sqlx::query_as::<_, Item>(
            r#"SELECT id, item_type_id, item_code, revision, is_latest,
                      external_id, external_url, properties, search_text,
                      created_by, created_at, updated_at, lifecycle_state, classification
               FROM items WHERE id = $1"#,
        )
        .bind(link.target_item_id)
        .fetch_one(&pool)
        .await?;

        let target_type = sqlx::query_as::<_, ItemType>(
            r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                      next_item_number, is_external, external_source, created_at
               FROM item_types WHERE id = $1"#,
        )
        .bind(target.item_type_id)
        .fetch_one(&pool)
        .await?;

        let target_fields = get_fields_for_type(&pool, target_type.id).await?;
        let target_label = get_item_label(&target, &target_fields, &target_type);

        outbound.push(HydratedLink {
            link_id: link.id,
            target_id: target.id,
            target_item_code: target.item_code,
            target_revision: target.revision,
            target_label,
            display_value: serde_json::Value::Null,
            target_type_slug: target_type.slug,
            is_suspect: link.is_suspect,
            pinned_target_revision: link.pinned_target_revision,
        });
    }

    // Get inbound links (to any revision of this item_code)
    let all_revisions = sqlx::query_scalar::<_, Uuid>(
        r#"SELECT id FROM items WHERE item_type_id = $1 AND item_code = $2"#,
    )
    .bind(item.item_type_id)
    .bind(&item.item_code)
    .fetch_all(&pool)
    .await?;

    let mut inbound_by_type: HashMap<Uuid, Vec<InboundLink>> = HashMap::new();
    let mut type_info: HashMap<Uuid, ItemTypeInfo> = HashMap::new();

    for rev_id in all_revisions {
        let inbound_links = sqlx::query_as::<_, ItemLink>(
            r#"SELECT id, source_item_id, source_field_key, target_item_id,
                      pinned_target_revision, is_suspect, metadata, created_at
               FROM item_links WHERE target_item_id = $1"#,
        )
        .bind(rev_id)
        .fetch_all(&pool)
        .await?;

        for link in inbound_links {
            let source = sqlx::query_as::<_, Item>(
                r#"SELECT id, item_type_id, item_code, revision, is_latest,
                          external_id, external_url, properties, search_text,
                          created_by, created_at, updated_at, lifecycle_state, classification
                   FROM items WHERE id = $1"#,
            )
            .bind(link.source_item_id)
            .fetch_one(&pool)
            .await?;

            let source_type = sqlx::query_as::<_, ItemType>(
                r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                          next_item_number, is_external, external_source, created_at
                   FROM item_types WHERE id = $1"#,
            )
            .bind(source.item_type_id)
            .fetch_one(&pool)
            .await?;

            let source_fields = get_fields_for_type(&pool, source_type.id).await?;
            let source_label = get_item_label(&source, &source_fields, &source_type);

            type_info.entry(source_type.id).or_insert(ItemTypeInfo {
                name: source_type.name,
                slug: source_type.slug,
                icon: source_type.icon,
            });

            inbound_by_type.entry(source.item_type_id).or_default().push(InboundLink {
                link_id: link.id,
                source_id: source.id,
                source_item_code: source.item_code,
                source_revision: source.revision,
                source_label,
                source_field_key: link.source_field_key,
                is_suspect: link.is_suspect,
                pinned_target_revision: link.pinned_target_revision,
            });
        }
    }

    let inbound: Vec<InboundLinkGroup> = inbound_by_type
        .into_iter()
        .map(|(type_id, items)| InboundLinkGroup {
            item_type: type_info.get(&type_id).cloned().unwrap(),
            items,
        })
        .collect();

    Ok(Json(ItemGraph { outbound, inbound }))
}

pub async fn get_item_audit(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Vec<AuditLogWithRevision>>> {
    let item = sqlx::query_as::<_, Item>(
        r#"SELECT id, item_type_id, item_code, revision, is_latest,
                  external_id, external_url, properties, search_text,
                  created_by, created_at, updated_at, lifecycle_state, classification
           FROM items WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Item not found".to_string()))?;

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
        r#"SELECT id, item_id, action, field_key, old_value, new_value, changed_by, changed_at
           FROM audit_logs WHERE item_id = ANY($1)
           ORDER BY changed_at"#,
    )
    .bind(&item_ids)
    .fetch_all(&pool)
    .await?;

    let result: Vec<AuditLogWithRevision> = logs
        .into_iter()
        .map(|log| {
            let revision = revision_map.get(&log.item_id).cloned().unwrap_or_default();
            AuditLogWithRevision { log, revision }
        })
        .collect();

    Ok(Json(result))
}

// Helper functions

async fn get_item_type_by_slug(pool: &PgPool, slug: &str) -> AppResult<ItemType> {
    sqlx::query_as::<_, ItemType>(
        r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                  next_item_number, is_external, external_source, created_at
           FROM item_types WHERE slug = $1"#,
    )
    .bind(slug)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("Item type '{}' not found", slug)))
}

async fn get_fields_for_type(pool: &PgPool, item_type_id: Uuid) -> AppResult<Vec<FieldDefinition>> {
    Ok(sqlx::query_as::<_, FieldDefinition>(
        r#"SELECT id, item_type_id, name, key, data_type, config, is_required, display_order
           FROM field_definitions WHERE item_type_id = $1 ORDER BY display_order, name"#,
    )
    .bind(item_type_id)
    .fetch_all(pool)
    .await?)
}

async fn hydrate_item(
    pool: &PgPool,
    item: Item,
    fields: &[FieldDefinition],
    item_type: &ItemType,
) -> AppResult<HydratedItem> {
    let label = get_item_label(&item, fields, item_type);

    // Build field lookup for display_field_key
    let field_map: std::collections::HashMap<&str, &FieldDefinition> =
        fields.iter().map(|f| (f.key.as_str(), f)).collect();

    // Get links
    let links_data = sqlx::query_as::<_, ItemLink>(
        r#"SELECT id, source_item_id, source_field_key, target_item_id,
                  pinned_target_revision, is_suspect, metadata, created_at
           FROM item_links WHERE source_item_id = $1"#,
    )
    .bind(item.id)
    .fetch_all(pool)
    .await?;

    let mut links = serde_json::Map::new();
    for link in &links_data {
        let target = sqlx::query_as::<_, Item>(
            r#"SELECT id, item_type_id, item_code, revision, is_latest,
                      external_id, external_url, properties, search_text,
                      created_by, created_at, updated_at, lifecycle_state, classification
               FROM items WHERE id = $1"#,
        )
        .bind(link.target_item_id)
        .fetch_one(pool)
        .await?;

        let target_type = sqlx::query_as::<_, ItemType>(
            r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                      next_item_number, is_external, external_source, created_at
               FROM item_types WHERE id = $1"#,
        )
        .bind(target.item_type_id)
        .fetch_one(pool)
        .await?;

        let target_fields = get_fields_for_type(pool, target_type.id).await?;
        let target_label = get_item_label(&target, &target_fields, &target_type);

        // Get display_value based on field's display_field_key config
        let display_value = if let Some(field) = field_map.get(link.source_field_key.as_str()) {
            if let Some(display_key) = field.config.get("display_field_key").and_then(|v| v.as_str()) {
                target.properties.get(display_key).cloned().unwrap_or(serde_json::Value::Null)
            } else {
                serde_json::Value::Null
            }
        } else {
            serde_json::Value::Null
        };

        links.insert(
            link.source_field_key.clone(),
            serde_json::json!({
                "link_id": link.id,
                "target_id": target.id,
                "target_item_code": target.item_code,
                "target_revision": target.revision,
                "target_label": target_label,
                "display_value": display_value,
                "target_type_slug": target_type.slug,
                "is_suspect": link.is_suspect,
                "pinned_target_revision": link.pinned_target_revision
            }),
        );
    }

    let lookups = compute_lookups(pool, &item, fields, 0).await?;

    Ok(HydratedItem {
        id: item.id,
        item_code: item.item_code,
        revision: item.revision,
        is_latest: item.is_latest,
        lifecycle_state: item.lifecycle_state,
        classification: item.classification,
        label,
        properties: item.properties,
        links: serde_json::Value::Object(links),
        lookups: serde_json::Value::Object(lookups),
        created_at: item.created_at,
        updated_at: item.updated_at,
    })
}

type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Resolve lookup fields by following each lookup's record_link to the
/// linked revision. Chained lookups recurse; table-level lookup cycles are
/// rejected when fields are created, and depth is capped as a backstop.
fn compute_lookups<'a>(
    pool: &'a PgPool,
    item: &'a Item,
    fields: &'a [FieldDefinition],
    depth: usize,
) -> BoxFuture<'a, AppResult<serde_json::Map<String, serde_json::Value>>> {
    Box::pin(async move {
        let mut lookups = serde_json::Map::new();
        let lookup_fields: Vec<&FieldDefinition> = fields.iter().filter(|f| f.data_type == "lookup").collect();
        if lookup_fields.is_empty() || depth > 8 {
            return Ok(lookups);
        }

        for field in lookup_fields {
            let link_key = field.config.get("link_field_key").and_then(|v| v.as_str()).unwrap_or_default();
            let target_key = field.config.get("target_field_key").and_then(|v| v.as_str()).unwrap_or_default();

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
                    let target_fields = get_fields_for_type(pool, target.item_type_id).await?;
                    let is_lookup = target_fields.iter().any(|f| f.key == target_key && f.data_type == "lookup");
                    if is_lookup {
                        compute_lookups(pool, &target, &target_fields, depth + 1)
                            .await?
                            .remove(target_key)
                            .unwrap_or(serde_json::Value::Null)
                    } else {
                        target.properties.get(target_key).cloned().unwrap_or(serde_json::Value::Null)
                    }
                }
            };
            lookups.insert(field.key.clone(), value);
        }
        Ok(lookups)
    })
}

fn get_item_label(item: &Item, fields: &[FieldDefinition], item_type: &ItemType) -> String {
    if let Some(ref label_key) = item_type.label_field_key {
        if let Some(value) = item.properties.get(label_key) {
            if let Some(s) = value.as_str() {
                return s.to_string();
            }
        }
    }

    // Fallback to first text field
    for field in fields {
        if field.data_type == "text" {
            if let Some(value) = item.properties.get(&field.key) {
                if let Some(s) = value.as_str() {
                    return s.to_string();
                }
            }
        }
    }

    // Fallback to item_code
    item.item_code.clone()
}

fn build_search_text(item_code: &str, revision: &str, properties: &serde_json::Value) -> String {
    let mut parts = vec![item_code.to_lowercase(), revision.to_lowercase()];

    if let Some(obj) = properties.as_object() {
        for value in obj.values() {
            match value {
                serde_json::Value::String(s) => parts.push(s.to_lowercase()),
                serde_json::Value::Number(n) => parts.push(n.to_string()),
                serde_json::Value::Object(o) => {
                    // unit_number
                    if let Some(v) = o.get("value") {
                        parts.push(v.to_string());
                    }
                    if let Some(u) = o.get("unit") {
                        if let Some(s) = u.as_str() {
                            parts.push(s.to_lowercase());
                        }
                    }
                }
                _ => {}
            }
        }
    }

    parts.join(" ")
}

/// Next revision letter: A -> B, Z -> AA, AZ -> BA. Legacy "1.A" input is accepted.
fn next_revision(current: &str) -> String {
    let letters = current.rsplit('.').next().unwrap_or("");
    if letters.is_empty() || !letters.chars().all(|c| c.is_ascii_uppercase()) {
        return "A".to_string();
    }

    let mut chars: Vec<u8> = letters.bytes().collect();
    let mut i = chars.len();
    loop {
        if i == 0 {
            chars.insert(0, b'A');
            break;
        }
        i -= 1;
        if chars[i] == b'Z' {
            chars[i] = b'A';
        } else {
            chars[i] += 1;
            break;
        }
    }
    String::from_utf8(chars).unwrap()
}

async fn create_link_internal(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    source_id: Uuid,
    field_key: &str,
    target_id: Uuid,
    fields: &[FieldDefinition],
    pool: &PgPool,
) -> AppResult<()> {
    // Find the field definition
    let field = fields
        .iter()
        .find(|f| f.key == field_key && f.data_type == "record_link")
        .ok_or_else(|| AppError::Validation(
            [(field_key.to_string(), "Not a record_link field".to_string())].into_iter().collect()
        ))?;

    // Get target type from config
    let target_type_id = field.config
        .get("target_item_type_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| AppError::Validation(
            [(field_key.to_string(), "Invalid field configuration".to_string())].into_iter().collect()
        ))?;

    // Verify target exists and is of correct type
    let target = sqlx::query_as::<_, Item>(
        r#"SELECT id, item_type_id, item_code, revision, is_latest,
                  external_id, external_url, properties, search_text,
                  created_by, created_at, updated_at, lifecycle_state, classification
           FROM items WHERE id = $1"#,
    )
    .bind(target_id)
    .fetch_optional(&*pool)
    .await?
    .ok_or_else(|| AppError::Validation(
        [(field_key.to_string(), "Target item not found".to_string())].into_iter().collect()
    ))?;

    if target.item_type_id != target_type_id {
        return Err(AppError::Validation(
            [(field_key.to_string(), "Target item is not of the expected type".to_string())].into_iter().collect()
        ));
    }

    if !target.is_latest {
        return Err(AppError::Validation(
            [(field_key.to_string(), "Target must be the latest revision".to_string())].into_iter().collect()
        ));
    }

    // Create the link
    let link_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO item_links (id, source_item_id, source_field_key, target_item_id)
           VALUES ($1, $2, $3, $4)"#,
    )
    .bind(link_id)
    .bind(source_id)
    .bind(field_key)
    .bind(target_id)
    .execute(&mut **tx)
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::next_revision;

    #[test]
    fn revision_letters_increment() {
        assert_eq!(next_revision("A"), "B");
        assert_eq!(next_revision("Z"), "AA");
        assert_eq!(next_revision("AZ"), "BA");
        assert_eq!(next_revision("ZZ"), "AAA");
        assert_eq!(next_revision("1.C"), "D");
    }
}
