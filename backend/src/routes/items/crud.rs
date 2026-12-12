use axum::{
    extract::{Path, State},
    Json,
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::Actor;
use crate::audit::{insert_audit, insert_outbox};
use crate::data_quality;
use crate::error::{AppError, AppResult};
use crate::graph_engine;
use crate::models::*;
use crate::schema_validator;

use super::hydrate::{
    build_search_text, fetch_hydrated, get_fields_for_type, get_item_type_by_slug, hydrate_item,
    load_item_for_update,
};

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
                  next_item_number, is_external, external_source, created_at, id_mode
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
    actor: Actor,
    Json(input): Json<CreateItem>,
) -> AppResult<Json<HydratedItem>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let fields = get_fields_for_type(&pool, item_type.id).await?;

    // Validate properties
    let properties = schema_validator::validate_properties(&input.properties, &fields, true)?;

    // Parse links up front so a bad payload fails before any write
    let mut link_sets = Vec::new();
    if let Some(links_obj) = input.links.as_object() {
        for (field_key, value) in links_obj {
            let field = graph_engine::link_field(&fields, field_key)?;
            link_sets.push((field, graph_engine::parse_link_targets(field, value)?));
        }
    }

    let mut tx = pool.begin().await?;

    // Serialize writes to this table so unique checks and new IDs can't race
    data_quality::lock_item_type(&mut tx, item_type.id).await?;

    let item_code = match item_type.id_mode.as_str() {
        ID_MODE_USER => {
            let code = input
                .item_code
                .as_deref()
                .map(str::trim)
                .unwrap_or_default();
            validate_user_item_code(code)?;
            let used: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM items WHERE item_type_id = $1 AND item_code = $2)",
            )
            .bind(item_type.id)
            .bind(code)
            .fetch_one(&mut *tx)
            .await?;
            if used {
                return Err(item_code_error(format!("Already used by {}", code)));
            }
            code.to_string()
        }
        _ => {
            if input.item_code.is_some() {
                return Err(item_code_error(
                    "This table generates its own IDs; leave the ID out".to_string(),
                ));
            }
            // Generate item code atomically
            let next_number: i32 = sqlx::query_scalar(
                "UPDATE item_types SET next_item_number = next_item_number + 1 WHERE id = $1 RETURNING next_item_number - 1"
            )
            .bind(item_type.id)
            .fetch_one(&mut *tx)
            .await?;
            format!("{}-{:03}", item_type.code_prefix, next_number)
        }
    };

    let property_keys: Vec<String> = properties
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    data_quality::check_unique_fields(
        &mut tx,
        item_type.id,
        &fields,
        properties.as_object().unwrap_or(&serde_json::Map::new()),
        &property_keys,
        None,
    )
    .await?;

    // Build search text
    let search_text = build_search_text(&item_code, "A", &properties);

    let id = Uuid::now_v7();
    let now = chrono::Utc::now();

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest,
                              properties, search_text, created_by, created_by_id,
                              created_at, updated_at)
           VALUES ($1, $2, $3, 'A', true, $4, $5, $6, $7, $8, $8)"#,
    )
    .bind(id)
    .bind(item_type.id)
    .bind(&item_code)
    .bind(&properties)
    .bind(&search_text)
    .bind(&actor.name)
    .bind(actor.id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    insert_audit(
        &mut tx,
        &actor,
        id,
        "CREATE",
        None,
        None,
        Some(properties.clone()),
        now,
    )
    .await?;

    // Links: one ADD_LINK audit row per target
    for (field, targets) in &link_sets {
        graph_engine::create_links_for_field(&mut tx, &actor, id, field, targets, now).await?;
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

/// Edit a Draft item in place. Released and Obsolete items are immutable (409).
pub async fn update_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
    Json(input): Json<UpdateItem>,
) -> AppResult<Json<HydratedItem>> {
    let expected_updated_at = input.expected_updated_at.ok_or_else(|| {
        AppError::Validation(std::collections::HashMap::from([(
            "expected_updated_at".to_string(),
            "Required: send back the updated_at you loaded".to_string(),
        )]))
    })?;

    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;

    check_editable(&item)?;
    if let Err(conflict) = check_not_stale(&mut tx, &pool, &item, expected_updated_at).await {
        tx.rollback().await?;
        return Err(conflict);
    }

    let fields = get_fields_for_type(&pool, item.item_type_id).await?;
    let now = chrono::Utc::now();

    // Properties: merge, null clears a key
    let mut changed = false;
    let merged = match input.properties {
        Some(ref props) => {
            let edit = merge_properties(&mut tx, &item, &fields, props).await?;
            for (key, old_value, new_value) in edit.changes {
                changed = true;
                insert_audit(
                    &mut tx,
                    &actor,
                    id,
                    "UPDATE_FIELD",
                    Some(&key),
                    old_value,
                    new_value,
                    now,
                )
                .await?;
            }
            edit.merged
        }
        None => item.properties.as_object().cloned().unwrap_or_default(),
    };
    let new_properties = serde_json::Value::Object(merged);

    // Classification
    let mut classification = item.classification.clone();
    if let Some(new_class) = input.classification.clone() {
        if new_class != item.classification {
            changed = true;
            insert_audit(
                &mut tx,
                &actor,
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

    // Links: null clears; a UUID (or, on multi-record fields, a list of
    // UUIDs) replaces the field's targets
    if let Some(links_map) = input.links.as_ref().and_then(|l| l.as_object()) {
        for (field_key, value) in links_map {
            let field = graph_engine::link_field(&fields, field_key)?;
            let targets = graph_engine::parse_link_targets(field, value)?;
            if graph_engine::create_links_for_field(&mut tx, &actor, id, field, &targets, now)
                .await?
            {
                changed = true;
            }
        }
    }

    if changed {
        save_item_properties(&mut tx, &item, &new_properties, &classification, now).await?;
    }

    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
}

/// Only Drafts can be edited; In Review, Released and Obsolete are locked.
pub(crate) fn check_editable(item: &Item) -> AppResult<()> {
    if item.lifecycle_state == LIFECYCLE_DRAFT {
        return Ok(());
    }
    Err(AppError::Locked(
        if item.lifecycle_state == LIFECYCLE_IN_REVIEW {
            format!(
                "{} {} is waiting for approval and cannot be edited; an approver must reject it back to Draft first",
                item.item_code, item.revision
            )
        } else {
            format!(
                "{} {} is {} and cannot be edited; create a new revision instead",
                item.item_code, item.revision, item.lifecycle_state
            )
        },
    ))
}

/// Optimistic concurrency: refuse the edit if anyone changed the row since
/// the client loaded it. Postgres keeps microseconds, so compare at that precision.
pub(crate) async fn check_not_stale(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    pool: &PgPool,
    item: &Item,
    expected_updated_at: chrono::DateTime<chrono::Utc>,
) -> AppResult<()> {
    if item.updated_at.timestamp_micros() == expected_updated_at.timestamp_micros() {
        return Ok(());
    }
    let changed_by: String = sqlx::query_scalar(
        // The write that bumped updated_at stamps its audit rows with the same time;
        // suspect flags from linked items add audit rows without touching updated_at.
        "SELECT changed_by FROM audit_logs WHERE item_id = $1 AND changed_at = $2 ORDER BY id DESC LIMIT 1",
    )
    .bind(item.id)
    .bind(item.updated_at)
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or_else(|| item.created_by.clone());
    Err(AppError::EditConflict {
        current: Box::new(fetch_hydrated(pool, item.id).await?),
        changed_by,
        changed_at: item.updated_at,
    })
}

/// `PATCH /api/item-types/{slug}/items/bulk`: a block pasted from Excel.
/// All rows save together or none do; errors are keyed `"{row}.{field}"`.
pub async fn bulk_update_items(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    actor: Actor,
    Json(input): Json<BulkUpdate>,
) -> AppResult<Json<Vec<HydratedItem>>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let fields = get_fields_for_type(&pool, item_type.id).await?;
    let now = chrono::Utc::now();
    let mut errors = std::collections::HashMap::new();

    let mut tx = pool.begin().await?;
    for (index, row) in input.updates.iter().enumerate() {
        let Some(expected) = row.expected_updated_at else {
            errors.insert(
                format!("{}.expected_updated_at", index),
                "Required: send back the updated_at you loaded".to_string(),
            );
            continue;
        };
        let item = load_item_for_update(&mut tx, row.id).await?;
        if item.item_type_id != item_type.id {
            return Err(AppError::NotFound(format!(
                "Item {} is not in this table",
                row.id
            )));
        }
        check_editable(&item)?;
        if let Err(conflict) = check_not_stale(&mut tx, &pool, &item, expected).await {
            tx.rollback().await?;
            return Err(conflict);
        }
        match merge_properties(&mut tx, &item, &fields, &row.properties).await {
            Ok(edit) => {
                if edit.changes.is_empty() {
                    continue;
                }
                for (key, old_value, new_value) in edit.changes {
                    insert_audit(
                        &mut tx,
                        &actor,
                        item.id,
                        "UPDATE_FIELD",
                        Some(&key),
                        old_value,
                        new_value,
                        now,
                    )
                    .await?;
                }
                save_item_properties(
                    &mut tx,
                    &item,
                    &serde_json::Value::Object(edit.merged),
                    &item.classification,
                    now,
                )
                .await?;
            }
            Err(AppError::Validation(e)) => {
                errors.extend(e.into_iter().map(|(k, v)| (format!("{}.{}", index, k), v)));
            }
            Err(e) => return Err(e),
        }
    }
    if !errors.is_empty() {
        tx.rollback().await?;
        return Err(AppError::Validation(errors));
    }
    tx.commit().await?;

    let mut items = Vec::with_capacity(input.updates.len());
    for row in &input.updates {
        items.push(fetch_hydrated(&pool, row.id).await?);
    }
    Ok(Json(items))
}

/// The outcome of merging an edit into a record's properties.
pub(crate) struct PropertyEdit {
    pub merged: serde_json::Map<String, serde_json::Value>,
    /// (field key, old value, new value) for each key the edit changed.
    pub changes: Vec<(String, Option<serde_json::Value>, Option<serde_json::Value>)>,
}

/// Validate `props` against the table's fields and merge them into `item`'s
/// properties (null clears a key). A unique rule only blocks values this
/// edit introduces, so legacy duplicates can still have other fields edited.
pub(crate) async fn merge_properties(
    conn: &mut sqlx::PgConnection,
    item: &Item,
    fields: &[FieldDefinition],
    props: &serde_json::Value,
) -> AppResult<PropertyEdit> {
    let validated = schema_validator::validate_properties(props, fields, false)?;
    let validated = validated.as_object().cloned().unwrap_or_default();
    let raw = props.as_object().cloned().unwrap_or_default();
    let old_props = item.properties.as_object().cloned().unwrap_or_default();

    let mut merged = old_props.clone();
    let mut changes = Vec::new();
    for key in raw.keys() {
        let old_value = old_props.get(key).cloned();
        let new_value = validated.get(key).cloned();
        if old_value == new_value {
            continue;
        }
        match &new_value {
            Some(v) => {
                merged.insert(key.clone(), v.clone());
            }
            None => {
                merged.remove(key);
            }
        }
        changes.push((key.clone(), old_value, new_value));
    }

    let changed_keys: Vec<String> = changes.iter().map(|(k, _, _)| k.clone()).collect();
    if fields
        .iter()
        .any(|f| data_quality::is_unique(f) && changed_keys.contains(&f.key))
    {
        data_quality::lock_item_type(&mut *conn, item.item_type_id).await?;
        data_quality::check_unique_fields(
            &mut *conn,
            item.item_type_id,
            fields,
            &merged,
            &changed_keys,
            Some(&item.item_code),
        )
        .await?;
    }
    Ok(PropertyEdit { merged, changes })
}

/// Write a Draft's new properties and classification, bump `updated_at`
/// and queue an ITEM_UPDATED event.
pub(crate) async fn save_item_properties(
    conn: &mut sqlx::PgConnection,
    item: &Item,
    properties: &serde_json::Value,
    classification: &Option<String>,
    now: chrono::DateTime<chrono::Utc>,
) -> AppResult<()> {
    let search_text = build_search_text(&item.item_code, &item.revision, properties);
    sqlx::query(
        "UPDATE items SET properties = $1, search_text = $2, classification = $3, updated_at = $4 WHERE id = $5",
    )
    .bind(properties)
    .bind(&search_text)
    .bind(classification)
    .bind(now)
    .bind(item.id)
    .execute(&mut *conn)
    .await?;

    insert_outbox(
        &mut *conn,
        "item",
        item.id,
        "ITEM_UPDATED",
        serde_json::json!({ "item_code": item.item_code, "revision": item.revision }),
    )
    .await
}

fn item_code_error(message: String) -> AppError {
    AppError::Validation(std::collections::HashMap::from([(
        "item_code".to_string(),
        message,
    )]))
}

/// A team-chosen ID: 1-64 letters, digits, `.`, `_`, `/` or `-`, starting
/// with a letter or digit.
pub(crate) fn validate_user_item_code(code: &str) -> AppResult<()> {
    if code.is_empty() {
        return Err(item_code_error("Enter the record's ID".to_string()));
    }
    let re = regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._/-]{0,63}$").unwrap();
    if !re.is_match(code) {
        return Err(item_code_error(
            "IDs use letters, numbers, '.', '_', '/' or '-' (up to 64), starting with a letter or number".to_string(),
        ));
    }
    Ok(())
}
