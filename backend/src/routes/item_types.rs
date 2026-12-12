use axum::{
    extract::{Path, State},
    Json,
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::Actor;
use crate::audit::insert_outbox;
use crate::data_quality;
use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::schema_validator;

pub async fn list_item_types(
    State(pool): State<PgPool>,
) -> AppResult<Json<Vec<ItemTypeWithFields>>> {
    let item_types = sqlx::query_as::<_, ItemType>(
        r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                  next_item_number, is_external, external_source, created_at, id_mode
           FROM item_types ORDER BY name"#,
    )
    .fetch_all(&pool)
    .await?;

    let mut result = Vec::new();
    for item_type in item_types {
        let fields = sqlx::query_as::<_, FieldDefinition>(
            r#"SELECT id, item_type_id, name, key, data_type, config, is_required, display_order
               FROM field_definitions WHERE item_type_id = $1 ORDER BY display_order, name"#,
        )
        .bind(item_type.id)
        .fetch_all(&pool)
        .await?;

        let item_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM items WHERE item_type_id = $1 AND is_latest = true",
        )
        .bind(item_type.id)
        .fetch_one(&pool)
        .await?;

        result.push(ItemTypeWithFields {
            item_type,
            fields,
            item_count,
        });
    }

    Ok(Json(result))
}

pub async fn get_item_type(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
) -> AppResult<Json<ItemTypeWithFields>> {
    let item_type = sqlx::query_as::<_, ItemType>(
        r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                  next_item_number, is_external, external_source, created_at, id_mode
           FROM item_types WHERE slug = $1"#,
    )
    .bind(&slug)
    .fetch_optional(&pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("Item type '{}' not found", slug)))?;

    let fields = sqlx::query_as::<_, FieldDefinition>(
        r#"SELECT id, item_type_id, name, key, data_type, config, is_required, display_order
           FROM field_definitions WHERE item_type_id = $1 ORDER BY display_order, name"#,
    )
    .bind(item_type.id)
    .fetch_all(&pool)
    .await?;

    let item_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM items WHERE item_type_id = $1 AND is_latest = true",
    )
    .bind(item_type.id)
    .fetch_one(&pool)
    .await?;

    Ok(Json(ItemTypeWithFields {
        item_type,
        fields,
        item_count,
    }))
}

pub async fn create_item_type(
    State(pool): State<PgPool>,
    _actor: Actor,
    Json(input): Json<CreateItemType>,
) -> AppResult<Json<ItemTypeWithFields>> {
    let id_mode = input
        .id_mode
        .clone()
        .unwrap_or_else(|| ID_MODE_AUTO.to_string());
    if id_mode != ID_MODE_AUTO && id_mode != ID_MODE_USER {
        return Err(AppError::Validation(
            [(
                "id_mode".to_string(),
                "Must be 'auto' or 'user'".to_string(),
            )]
            .into_iter()
            .collect(),
        ));
    }

    let prefix_regex = regex::Regex::new(r"^[A-Z][A-Z0-9]{1,9}$").unwrap();
    let code_prefix = match input
        .code_prefix
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(prefix) => {
            // Validate code_prefix format
            if !prefix
                .chars()
                .next()
                .map(|c| c.is_ascii_uppercase())
                .unwrap_or(false)
            {
                return Err(AppError::Validation(
                    [(
                        "code_prefix".to_string(),
                        "Must start with an uppercase letter".to_string(),
                    )]
                    .into_iter()
                    .collect(),
                ));
            }
            if !prefix_regex.is_match(prefix) {
                return Err(AppError::Validation(
                    [(
                        "code_prefix".to_string(),
                        "Must be 2-10 uppercase letters/numbers, starting with a letter"
                            .to_string(),
                    )]
                    .into_iter()
                    .collect(),
                ));
            }
            prefix.to_string()
        }
        // Tables using the team's own IDs never show the prefix, so pick a free one
        None if id_mode == ID_MODE_USER => derive_code_prefix(&pool, &input.name).await?,
        None => {
            return Err(AppError::Validation(
                [(
                    "code_prefix".to_string(),
                    "Required when the table generates its own IDs".to_string(),
                )]
                .into_iter()
                .collect(),
            ))
        }
    };

    let slug = to_slug(&input.name);
    let id = Uuid::now_v7();
    let icon = input.icon.unwrap_or_else(|| "table".to_string());

    let mut tx = pool.begin().await?;

    // Create the item type
    sqlx::query(
        r#"INSERT INTO item_types (id, name, slug, code_prefix, description, icon, id_mode)
           VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
    )
    .bind(id)
    .bind(&input.name)
    .bind(&slug)
    .bind(&code_prefix)
    .bind(&input.description)
    .bind(&icon)
    .bind(&id_mode)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        if let sqlx::Error::Database(ref db_err) = e {
            if db_err.constraint() == Some("item_types_name_key") {
                return AppError::Validation(
                    [("name".to_string(), "Name already exists".to_string())]
                        .into_iter()
                        .collect(),
                );
            }
            if db_err.constraint() == Some("item_types_code_prefix_key") {
                return AppError::Validation(
                    [(
                        "code_prefix".to_string(),
                        "Code prefix already exists".to_string(),
                    )]
                    .into_iter()
                    .collect(),
                );
            }
            if db_err.constraint() == Some("item_types_slug_key") {
                return AppError::Validation(
                    [(
                        "name".to_string(),
                        "A similar name already exists".to_string(),
                    )]
                    .into_iter()
                    .collect(),
                );
            }
        }
        AppError::Database(e)
    })?;

    // Create outbox event
    let event_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO outbox_events (id, aggregate_type, aggregate_id, event_type, payload)
           VALUES ($1, 'item_type', $2, 'ITEM_TYPE_CREATED', $3)"#,
    )
    .bind(event_id)
    .bind(id)
    .bind(serde_json::json!({ "name": input.name, "slug": slug, "id_mode": id_mode }))
    .execute(&mut *tx)
    .await?;

    // Create initial fields if provided
    let mut fields = Vec::new();
    let mut label_field_key: Option<String> = None;

    if let Some(field_inputs) = input.fields {
        for (idx, field_input) in field_inputs.into_iter().enumerate() {
            let field = create_field_internal(&mut tx, id, field_input, idx as i32).await?;

            // Set first text field as label field
            if label_field_key.is_none() && field.data_type == "text" {
                label_field_key = Some(field.key.clone());
            }

            fields.push(field);
        }
    }

    // Update label_field_key if we found a text field
    if let Some(ref key) = label_field_key {
        sqlx::query("UPDATE item_types SET label_field_key = $1 WHERE id = $2")
            .bind(key)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }

    tx.commit().await?;

    let item_type = ItemType {
        id,
        name: input.name,
        slug,
        code_prefix,
        description: input.description,
        icon,
        label_field_key,
        next_item_number: 1,
        is_external: false,
        external_source: None,
        created_at: chrono::Utc::now(),
        id_mode,
    };

    Ok(Json(ItemTypeWithFields {
        item_type,
        fields,
        item_count: 0,
    }))
}

pub async fn create_field(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    _actor: Actor,
    Json(input): Json<CreateFieldDefinition>,
) -> AppResult<Json<FieldWithViolations>> {
    let item_type = sqlx::query_as::<_, ItemType>(
        r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                  next_item_number, is_external, external_source, created_at, id_mode
           FROM item_types WHERE slug = $1"#,
    )
    .bind(&slug)
    .fetch_optional(&pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("Item type '{}' not found", slug)))?;

    let mut tx = pool.begin().await?;

    let max_order: Option<i32> = sqlx::query_scalar(
        "SELECT MAX(display_order) FROM field_definitions WHERE item_type_id = $1",
    )
    .bind(item_type.id)
    .fetch_one(&mut *tx)
    .await?;

    let display_order = input
        .display_order
        .unwrap_or_else(|| max_order.unwrap_or(-1) + 1);

    let field = create_field_internal(&mut tx, item_type.id, input, display_order).await?;

    // Update label_field_key if this is the first text field and none is set
    if item_type.label_field_key.is_none() && field.data_type == "text" {
        sqlx::query("UPDATE item_types SET label_field_key = $1 WHERE id = $2")
            .bind(&field.key)
            .bind(item_type.id)
            .execute(&mut *tx)
            .await?;
    }

    tx.commit().await?;

    // A new column has no data yet unless it is a required one; report anyway
    let violations = data_quality::count_field_violations(&pool, item_type.id, &field.key).await?;
    Ok(Json(FieldWithViolations { field, violations }))
}

/// Change a field's rules or required flag. Rules may be added over data
/// that breaks them (the response counts the violations); turning off
/// "allow multiple" while records hold several links is a 409.
pub async fn update_field(
    State(pool): State<PgPool>,
    Path((slug, field_id)): Path<(String, Uuid)>,
    _actor: Actor,
    Json(input): Json<UpdateFieldDefinition>,
) -> AppResult<Json<FieldWithViolations>> {
    let item_type = sqlx::query_as::<_, ItemType>(
        r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                  next_item_number, is_external, external_source, created_at, id_mode
           FROM item_types WHERE slug = $1"#,
    )
    .bind(&slug)
    .fetch_optional(&pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("Item type '{}' not found", slug)))?;

    let mut tx = pool.begin().await?;
    let field = sqlx::query_as::<_, FieldDefinition>(
        r#"SELECT id, item_type_id, name, key, data_type, config, is_required, display_order
           FROM field_definitions WHERE id = $1 AND item_type_id = $2 FOR UPDATE"#,
    )
    .bind(field_id)
    .bind(item_type.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound("Field not found".to_string()))?;

    if field.data_type == "lookup" && input.is_required == Some(true) {
        return Err(AppError::Validation(
            [(
                "is_required".to_string(),
                "Lookup fields cannot be required".to_string(),
            )]
            .into_iter()
            .collect(),
        ));
    }

    let config = match input.config {
        Some(ref new_config) => {
            // Keep type settings (target table, unit, options) unless the caller sends them
            let mut merged = field.config.as_object().cloned().unwrap_or_default();
            if let Some(obj) = new_config.as_object() {
                for (k, v) in obj {
                    merged.insert(k.clone(), v.clone());
                }
            }
            schema_validator::validate_field_config(
                &field.data_type,
                &serde_json::Value::Object(merged),
                item_type.id,
                &mut tx,
            )
            .await?
        }
        None => field.config.clone(),
    };
    if field.data_type == "record_link"
        && config.get("target_item_type_id") != field.config.get("target_item_type_id")
    {
        return Err(AppError::Validation(
            [(
                "config".to_string(),
                "A link column's target table cannot be changed".to_string(),
            )]
            .into_iter()
            .collect(),
        ));
    }

    let was_multi = field
        .config
        .get("allow_multiple")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_multi = config
        .get("allow_multiple")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if was_multi && !is_multi {
        let crowded: Option<String> = sqlx::query_scalar(
            r#"SELECT i.item_code FROM item_links l JOIN items i ON i.id = l.source_item_id
               WHERE i.item_type_id = $1 AND l.source_field_key = $2
               GROUP BY l.source_item_id, i.item_code HAVING COUNT(*) > 1
               ORDER BY i.item_code LIMIT 1"#,
        )
        .bind(item_type.id)
        .bind(&field.key)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(code) = crowded {
            return Err(AppError::Conflict(format!(
                "Cannot allow only one record: {} and possibly others link to several. Remove the extra links first",
                code
            )));
        }
    }

    let is_required = input.is_required.unwrap_or(field.is_required);
    sqlx::query("UPDATE field_definitions SET config = $1, is_required = $2 WHERE id = $3")
        .bind(&config)
        .bind(is_required)
        .bind(field.id)
        .execute(&mut *tx)
        .await?;

    insert_outbox(
        &mut tx,
        "item_type",
        item_type.id,
        "FIELD_UPDATED",
        serde_json::json!({ "field_key": field.key, "config": config, "is_required": is_required }),
    )
    .await?;
    tx.commit().await?;

    let violations = data_quality::count_field_violations(&pool, item_type.id, &field.key).await?;
    Ok(Json(FieldWithViolations {
        field: FieldDefinition {
            config,
            is_required,
            ..field
        },
        violations,
    }))
}

async fn create_field_internal(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    item_type_id: Uuid,
    input: CreateFieldDefinition,
    display_order: i32,
) -> AppResult<FieldDefinition> {
    let key = to_key(&input.name);

    // Validate key format and reserved names
    let reserved_keys = [
        "id",
        "item_code",
        "revision",
        "lifecycle_state",
        "classification",
        "links",
        "lookups",
        "created_at",
        "updated_at",
    ];
    if reserved_keys.contains(&key.as_str()) {
        return Err(AppError::Validation(
            [(
                "name".to_string(),
                format!("'{}' is a reserved field name", key),
            )]
            .into_iter()
            .collect(),
        ));
    }

    let key_regex = regex::Regex::new(r"^[a-z][a-z0-9_]{0,62}$").unwrap();
    if !key_regex.is_match(&key) {
        return Err(AppError::Validation(
            [("name".to_string(), "Invalid field name format".to_string())]
                .into_iter()
                .collect(),
        ));
    }

    // Validate data_type
    let valid_types = [
        "text",
        "number",
        "boolean",
        "enum",
        "unit_number",
        "record_link",
        "lookup",
    ];
    if !valid_types.contains(&input.data_type.as_str()) {
        return Err(AppError::Validation(
            [(
                "data_type".to_string(),
                format!(
                    "Invalid data type. Must be one of: {}",
                    valid_types.join(", ")
                ),
            )]
            .into_iter()
            .collect(),
        ));
    }

    // Validate is_required not allowed on lookup
    if input.data_type == "lookup" && input.is_required {
        return Err(AppError::Validation(
            [(
                "is_required".to_string(),
                "Lookup fields cannot be required".to_string(),
            )]
            .into_iter()
            .collect(),
        ));
    }

    // Validate config based on data_type
    let config = schema_validator::validate_field_config(
        &input.data_type,
        &input.config,
        item_type_id,
        &mut *tx,
    )
    .await?;

    let id = Uuid::now_v7();

    sqlx::query(
        r#"INSERT INTO field_definitions (id, item_type_id, name, key, data_type, config, is_required, display_order)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
    )
    .bind(id)
    .bind(item_type_id)
    .bind(&input.name)
    .bind(&key)
    .bind(&input.data_type)
    .bind(&config)
    .bind(input.is_required)
    .bind(display_order)
    .execute(&mut **tx)
    .await
    .map_err(|e| {
        if let sqlx::Error::Database(ref db_err) = e {
            if db_err.constraint() == Some("field_definitions_item_type_id_key_key") {
                return AppError::Validation(
                    [("name".to_string(), "A field with this name already exists".to_string())]
                        .into_iter()
                        .collect(),
                );
            }
        }
        AppError::Database(e)
    })?;

    // Create outbox event
    let event_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO outbox_events (id, aggregate_type, aggregate_id, event_type, payload)
           VALUES ($1, 'item_type', $2, 'FIELD_ADDED', $3)"#,
    )
    .bind(event_id)
    .bind(item_type_id)
    .bind(serde_json::json!({ "field_key": key, "data_type": input.data_type }))
    .execute(&mut **tx)
    .await?;

    Ok(FieldDefinition {
        id,
        item_type_id,
        name: input.name,
        key,
        data_type: input.data_type,
        config,
        is_required: input.is_required,
        display_order,
    })
}

pub async fn delete_field(
    State(pool): State<PgPool>,
    Path((slug, field_id)): Path<(String, Uuid)>,
    _actor: Actor,
) -> AppResult<axum::http::StatusCode> {
    let item_type = sqlx::query_as::<_, ItemType>(
        r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                  next_item_number, is_external, external_source, created_at, id_mode
           FROM item_types WHERE slug = $1"#,
    )
    .bind(&slug)
    .fetch_optional(&pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("Item type '{}' not found", slug)))?;

    let field = sqlx::query_as::<_, FieldDefinition>(
        r#"SELECT id, item_type_id, name, key, data_type, config, is_required, display_order
           FROM field_definitions WHERE id = $1 AND item_type_id = $2"#,
    )
    .bind(field_id)
    .bind(item_type.id)
    .fetch_optional(&pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Field not found".to_string()))?;

    // Check if any item has a non-null value for this key
    let has_values: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(
            SELECT 1 FROM items
            WHERE item_type_id = $1
            AND properties ? $2
            AND properties->>$2 IS NOT NULL
        )"#,
    )
    .bind(item_type.id)
    .bind(&field.key)
    .fetch_one(&pool)
    .await?;

    if has_values {
        return Err(AppError::Conflict(
            "Cannot delete field: some items have values for this field".to_string(),
        ));
    }

    // Check if any item_links use this field
    let has_links: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(
            SELECT 1 FROM item_links il
            JOIN items i ON i.id = il.source_item_id
            WHERE i.item_type_id = $1 AND il.source_field_key = $2
        )"#,
    )
    .bind(item_type.id)
    .bind(&field.key)
    .fetch_one(&pool)
    .await?;

    if has_links {
        return Err(AppError::Conflict(
            "Cannot delete field: some items have links using this field".to_string(),
        ));
    }

    // Check if any lookup field references this field
    let has_lookups: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(
            SELECT 1 FROM field_definitions
            WHERE data_type = 'lookup'
            AND (
                (config->>'link_field_key' = $1 AND item_type_id = $2)
                OR (config->>'target_field_key' = $1 AND config->>'target_item_type_id' = $3::text)
            )
        )"#,
    )
    .bind(&field.key)
    .bind(item_type.id)
    .bind(item_type.id)
    .fetch_one(&pool)
    .await?;

    if has_lookups {
        return Err(AppError::Conflict(
            "Cannot delete field: a lookup field references this field".to_string(),
        ));
    }

    let mut tx = pool.begin().await?;

    sqlx::query("DELETE FROM field_definitions WHERE id = $1")
        .bind(field_id)
        .execute(&mut *tx)
        .await?;

    // Create outbox event
    let event_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO outbox_events (id, aggregate_type, aggregate_id, event_type, payload)
           VALUES ($1, 'item_type', $2, 'FIELD_REMOVED', $3)"#,
    )
    .bind(event_id)
    .bind(item_type.id)
    .bind(serde_json::json!({ "field_key": field.key }))
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(axum::http::StatusCode::NO_CONTENT)
}

fn to_slug(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn to_key(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect::<String>()
        .split('_')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

/// A free code prefix for a table that uses its own IDs: the name's leading
/// letters and digits, uppercased, with a number added if already taken.
async fn derive_code_prefix(pool: &PgPool, name: &str) -> AppResult<String> {
    let mut base: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .skip_while(|c| !c.is_ascii_alphabetic())
        .take(6)
        .collect();
    if base.len() < 2 {
        base = format!("{}TBL", base).chars().take(6).collect();
    }
    for n in 0..1000 {
        let candidate = if n == 0 {
            base.clone()
        } else {
            format!("{}{}", base, n)
        };
        let taken: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM item_types WHERE code_prefix = $1)")
                .bind(&candidate)
                .fetch_one(pool)
                .await?;
        if !taken {
            return Ok(candidate);
        }
    }
    Err(AppError::Conflict(
        "Could not pick a code prefix for this table".to_string(),
    ))
}
