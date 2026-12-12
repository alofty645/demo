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
                  created_by, created_at, updated_at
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
                  created_by, created_at, updated_at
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
        r#"SELECT id, revision, is_latest, created_at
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
    let search_text = build_search_text(&item_code, "1.A", &properties);

    let id = Uuid::now_v7();
    let now = chrono::Utc::now();

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest,
                              properties, search_text, created_by, created_at, updated_at)
           VALUES ($1, $2, $3, '1.A', true, $4, $5, 'engineer', $6, $6)"#,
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
                  created_by, created_at, updated_at
           FROM items WHERE id = $1"#,
    )
    .bind(id)
    .fetch_one(&pool)
    .await?;

    let hydrated = hydrate_item(&pool, item, &fields, &item_type).await?;
    Ok(Json(hydrated))
}

pub async fn update_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Json(input): Json<UpdateItem>,
) -> AppResult<Json<HydratedItem>> {
    let item = sqlx::query_as::<_, Item>(
        r#"SELECT id, item_type_id, item_code, revision, is_latest,
                  external_id, external_url, properties, search_text,
                  created_by, created_at, updated_at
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

    let mut tx = pool.begin().await?;
    let now = chrono::Utc::now();

    // Determine if there are actual changes
    let mut has_property_changes = false;
    let mut has_link_changes = false;

    // Handle properties update
    let new_properties = if let Some(ref props) = input.properties {
        let validated = schema_validator::validate_properties(props, &fields, false)?;
        let old_props = item.properties.as_object().unwrap_or(&serde_json::Map::new()).clone();
        let new_props = validated.as_object().unwrap_or(&serde_json::Map::new()).clone();

        // Merge old and new properties
        let mut merged = old_props.clone();
        for (key, value) in new_props.iter() {
            if value.is_null() {
                if merged.contains_key(key) {
                    has_property_changes = true;
                    merged.remove(key);
                }
            } else {
                let old_value = old_props.get(key);
                if old_value != Some(value) {
                    has_property_changes = true;
                    merged.insert(key.clone(), value.clone());
                }
            }
        }

        serde_json::Value::Object(merged)
    } else {
        item.properties.clone()
    };

    // Check for link changes
    if let Some(ref links_obj) = input.links {
        if let Some(links_map) = links_obj.as_object() {
            for (field_key, target_id_val) in links_map {
                let existing_link = sqlx::query_as::<_, ItemLink>(
                    r#"SELECT id, source_item_id, source_field_key, target_item_id,
                              pinned_target_revision, is_suspect, metadata, created_at
                       FROM item_links WHERE source_item_id = $1 AND source_field_key = $2"#,
                )
                .bind(id)
                .bind(field_key)
                .fetch_optional(&mut *tx)
                .await?;

                if target_id_val.is_null() {
                    if existing_link.is_some() {
                        has_link_changes = true;
                    }
                } else if let Some(target_id_str) = target_id_val.as_str() {
                    let target_id = Uuid::parse_str(target_id_str).ok();
                    if let Some(existing) = existing_link {
                        if target_id != Some(existing.target_item_id) {
                            has_link_changes = true;
                        }
                    } else {
                        has_link_changes = true;
                    }
                }
            }
        }
    }

    // If no changes, return current item
    if !has_property_changes && !has_link_changes {
        let hydrated = hydrate_item(&pool, item, &fields, &item_type).await?;
        return Ok(Json(hydrated));
    }

    // Create new revision
    let next_rev = next_revision(&item.revision);
    let new_id = Uuid::now_v7();
    let search_text = build_search_text(&item.item_code, &next_rev, &new_properties);

    // Set old revision's is_latest to false
    sqlx::query("UPDATE items SET is_latest = false, updated_at = $1 WHERE id = $2")
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;

    // Create new item revision
    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest,
                              properties, search_text, created_by, created_at, updated_at)
           VALUES ($1, $2, $3, $4, true, $5, $6, 'engineer', $7, $7)"#,
    )
    .bind(new_id)
    .bind(item.item_type_id)
    .bind(&item.item_code)
    .bind(&next_rev)
    .bind(&new_properties)
    .bind(&search_text)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // Audit log for revision
    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, old_value, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'REVISE', $3, $4, 'engineer', $5)"#,
    )
    .bind(audit_id)
    .bind(new_id)
    .bind(serde_json::json!(&item.revision))
    .bind(serde_json::json!(&next_rev))
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // Create audit logs for changed fields
    if has_property_changes {
        if let Some(ref props) = input.properties {
            let old_props = item.properties.as_object().unwrap_or(&serde_json::Map::new()).clone();
            let new_props = props.as_object().unwrap_or(&serde_json::Map::new()).clone();

            for (key, new_value) in new_props.iter() {
                let old_value = old_props.get(key);
                if old_value != Some(new_value) && !new_value.is_null() {
                    let audit_id = Uuid::now_v7();
                    sqlx::query(
                        r#"INSERT INTO audit_logs (id, item_id, action, field_key, old_value, new_value, changed_by, changed_at)
                           VALUES ($1, $2, 'UPDATE_FIELD', $3, $4, $5, 'engineer', $6)"#,
                    )
                    .bind(audit_id)
                    .bind(new_id)
                    .bind(key)
                    .bind(old_value.cloned())
                    .bind(new_value.clone())
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }
    }

    // Copy existing links to new revision and handle updates
    let existing_links = sqlx::query_as::<_, ItemLink>(
        r#"SELECT id, source_item_id, source_field_key, target_item_id,
                  pinned_target_revision, is_suspect, metadata, created_at
           FROM item_links WHERE source_item_id = $1"#,
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;

    let mut updated_link_keys: std::collections::HashSet<String> = std::collections::HashSet::new();

    // Process link updates
    if let Some(ref links_obj) = input.links {
        if let Some(links_map) = links_obj.as_object() {
            for (field_key, target_id_val) in links_map {
                updated_link_keys.insert(field_key.clone());
                let existing_link = existing_links.iter().find(|l| l.source_field_key == *field_key);

                if target_id_val.is_null() {
                    // Link removed - audit log
                    if let Some(existing) = existing_link {
                        let audit_id = Uuid::now_v7();
                        sqlx::query(
                            r#"INSERT INTO audit_logs (id, item_id, action, field_key, old_value, changed_by, changed_at)
                               VALUES ($1, $2, 'REMOVE_LINK', $3, $4, 'engineer', $5)"#,
                        )
                        .bind(audit_id)
                        .bind(new_id)
                        .bind(field_key)
                        .bind(serde_json::json!(existing.target_item_id.to_string()))
                        .bind(now)
                        .execute(&mut *tx)
                        .await?;
                    }
                } else if let Some(target_id_str) = target_id_val.as_str() {
                    let target_id = Uuid::parse_str(target_id_str)
                        .map_err(|_| AppError::Validation(
                            [(field_key.clone(), "Invalid UUID".to_string())].into_iter().collect()
                        ))?;

                    // Create new link
                    create_link_internal(&mut tx, new_id, field_key, target_id, &fields, &pool).await?;

                    if let Some(existing) = existing_link {
                        if existing.target_item_id != target_id {
                            let audit_id = Uuid::now_v7();
                            sqlx::query(
                                r#"INSERT INTO audit_logs (id, item_id, action, field_key, old_value, new_value, changed_by, changed_at)
                                   VALUES ($1, $2, 'UPDATE_FIELD', $3, $4, $5, 'engineer', $6)"#,
                            )
                            .bind(audit_id)
                            .bind(new_id)
                            .bind(field_key)
                            .bind(serde_json::json!(existing.target_item_id.to_string()))
                            .bind(serde_json::json!(target_id_str))
                            .bind(now)
                            .execute(&mut *tx)
                            .await?;
                        }
                    } else {
                        let audit_id = Uuid::now_v7();
                        sqlx::query(
                            r#"INSERT INTO audit_logs (id, item_id, action, field_key, new_value, changed_by, changed_at)
                               VALUES ($1, $2, 'ADD_LINK', $3, $4, 'engineer', $5)"#,
                        )
                        .bind(audit_id)
                        .bind(new_id)
                        .bind(field_key)
                        .bind(serde_json::json!(target_id_str))
                        .bind(now)
                        .execute(&mut *tx)
                        .await?;
                    }
                }
            }
        }
    }

    // Copy unchanged links to new revision
    for link in existing_links {
        if !updated_link_keys.contains(&link.source_field_key) {
            // Find the latest revision of the target
            let target_latest = sqlx::query_as::<_, Item>(
                r#"SELECT id, item_type_id, item_code, revision, is_latest,
                          external_id, external_url, properties, search_text,
                          created_by, created_at, updated_at
                   FROM items WHERE item_type_id = (SELECT item_type_id FROM items WHERE id = $1)
                                AND item_code = (SELECT item_code FROM items WHERE id = $1)
                                AND is_latest = true"#,
            )
            .bind(link.target_item_id)
            .fetch_one(&mut *tx)
            .await?;

            let new_link_id = Uuid::now_v7();
            sqlx::query(
                r#"INSERT INTO item_links (id, source_item_id, source_field_key, target_item_id,
                                           pinned_target_revision, is_suspect, metadata, created_at)
                   VALUES ($1, $2, $3, $4, NULL, false, '{}', $5)"#,
            )
            .bind(new_link_id)
            .bind(new_id)
            .bind(&link.source_field_key)
            .bind(target_latest.id)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
    }

    // Handle inbound links (suspect propagation)
    let inbound_links = sqlx::query_as::<_, ItemLink>(
        r#"SELECT id, source_item_id, source_field_key, target_item_id,
                  pinned_target_revision, is_suspect, metadata, created_at
           FROM item_links WHERE target_item_id = $1 AND pinned_target_revision IS NULL"#,
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;

    for link in inbound_links {
        // Re-point to new revision and mark suspect
        sqlx::query(
            "UPDATE item_links SET target_item_id = $1, is_suspect = true WHERE id = $2"
        )
        .bind(new_id)
        .bind(link.id)
        .execute(&mut *tx)
        .await?;

        // Audit log for MARK_SUSPECT against source item
        let audit_id = Uuid::now_v7();
        sqlx::query(
            r#"INSERT INTO audit_logs (id, item_id, action, field_key, new_value, changed_by, changed_at)
               VALUES ($1, $2, 'MARK_SUSPECT', $3, $4, 'engineer', $5)"#,
        )
        .bind(audit_id)
        .bind(link.source_item_id)
        .bind(&link.source_field_key)
        .bind(serde_json::json!({ "target_item_id": new_id.to_string(), "reason": "target_revised" }))
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }

    // Create outbox event
    let event_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO outbox_events (id, aggregate_type, aggregate_id, event_type, payload)
           VALUES ($1, 'item', $2, 'ITEM_REVISED', $3)"#,
    )
    .bind(event_id)
    .bind(new_id)
    .bind(serde_json::json!({ "item_code": item.item_code, "old_revision": item.revision, "new_revision": next_rev }))
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    // Fetch and hydrate the new revision
    let new_item = sqlx::query_as::<_, Item>(
        r#"SELECT id, item_type_id, item_code, revision, is_latest,
                  external_id, external_url, properties, search_text,
                  created_by, created_at, updated_at
           FROM items WHERE id = $1"#,
    )
    .bind(new_id)
    .fetch_one(&pool)
    .await?;

    let hydrated = hydrate_item(&pool, new_item, &fields, &item_type).await?;
    Ok(Json(hydrated))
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
                  created_by, created_at, updated_at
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
                      created_by, created_at, updated_at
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
                          created_by, created_at, updated_at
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
                  created_by, created_at, updated_at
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
                      created_by, created_at, updated_at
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

    Ok(HydratedItem {
        id: item.id,
        item_code: item.item_code,
        revision: item.revision,
        is_latest: item.is_latest,
        label,
        properties: item.properties,
        links: serde_json::Value::Object(links),
        created_at: item.created_at,
        updated_at: item.updated_at,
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

fn next_revision(current: &str) -> String {
    // Format: "1.A", "1.B", ..., "1.Z", "1.AA", "1.AB", ...
    if current.is_empty() {
        return "1.A".to_string();
    }

    // Split on '.' to get major and letter parts
    let parts: Vec<&str> = current.splitn(2, '.').collect();
    let (major, letter_part) = if parts.len() == 2 {
        (parts[0], parts[1])
    } else {
        // Handle old format (just "A") - convert to "1.A" format
        ("1", current)
    };

    // Increment the letter part
    let chars: Vec<char> = letter_part.chars().collect();
    let mut result: Vec<char> = Vec::new();
    let mut carry = true;

    for c in chars.iter().rev() {
        if carry {
            if *c == 'Z' {
                result.push('A');
            } else {
                result.push(((*c as u8) + 1) as char);
                carry = false;
            }
        } else {
            result.push(*c);
        }
    }

    if carry {
        result.push('A');
    }

    let new_letter: String = result.into_iter().rev().collect();
    format!("{}.{}", major, new_letter)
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
                  created_by, created_at, updated_at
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
