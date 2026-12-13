use axum::{
    extract::{Path, Query, State},
    Extension, Json,
};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::actor::Actor;
use crate::audit::insert_outbox;
use crate::design::table::{self, TableOp};
use crate::design::{self, DesignPolicy, DraftInfo, DraftParam, OpenDraftInfo, Target};
use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::routes::items::hydrate::{get_fields_for_type, get_item_type_by_slug};
use crate::schema_validator;

pub async fn list_item_types(
    State(pool): State<PgPool>,
) -> AppResult<Json<Vec<ItemTypeWithFields>>> {
    let item_types = sqlx::query_as::<_, ItemType>(&format!(
        "SELECT {} FROM item_types ORDER BY name",
        ITEM_TYPE_COLUMNS
    ))
    .fetch_all(&pool)
    .await?;

    let mut conn = pool.acquire().await?;
    let mut result = Vec::with_capacity(item_types.len());
    for item_type in item_types {
        result.push(with_fields(&mut conn, item_type).await?);
    }

    Ok(Json(result))
}

/// A table with its fields; `open_draft` names someone's open table design
/// draft. `?draft=` shows that draft's columns and owner (and adds `draft`).
#[derive(Debug, serde::Serialize)]
pub struct ItemTypeView {
    #[serde(flatten)]
    pub item_type: ItemTypeWithFields,
    pub open_draft: Option<OpenDraftInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<DraftInfo>,
}

pub async fn get_item_type(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(dq): DraftParam,
) -> AppResult<Json<ItemTypeView>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut tx = pool.begin().await?;
    let target = Target::Table(item_type.id);
    let open_draft = design::open_draft_info(&mut tx, target).await?;
    let draft = match dq.draft {
        Some(_) => {
            let (_, d) = design::read_scope(&mut tx, &dq, target).await?;
            match d {
                Some(d) => Some(design::draft_info(&mut tx, &d).await?),
                None => None,
            }
        }
        None => None,
    };
    table::apply_read_draft(&mut tx, &dq, item_type.id).await?;
    // Re-read: a draft may change the owner or label column
    let item_type = get_item_type_by_slug(&mut *tx, &slug).await?;
    let view = with_fields(&mut tx, item_type).await?;
    tx.rollback().await?;
    Ok(Json(ItemTypeView {
        item_type: view,
        open_draft,
        draft,
    }))
}

/// `POST /api/item-types/{slug}/draft`: the caller's open table design draft,
/// opened if there is none (409 `DRAFT_OPEN` when someone else has one).
pub async fn open_table_draft(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(slug): Path<String>,
) -> AppResult<Json<DraftInfo>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut tx = pool.begin().await?;
    let draft = design::open_draft(&mut tx, Target::Table(item_type.id), &actor).await?;
    let info = design::draft_info(&mut tx, &draft).await?;
    tx.commit().await?;
    Ok(Json(info))
}

/// A table with its ordered fields and its count of current records.
async fn with_fields(
    conn: &mut PgConnection,
    item_type: ItemType,
) -> AppResult<ItemTypeWithFields> {
    let fields = get_fields_for_type(&mut *conn, item_type.id).await?;
    let item_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM items WHERE item_type_id = $1 AND is_latest = true",
    )
    .bind(item_type.id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(ItemTypeWithFields {
        item_type,
        fields,
        item_count,
    })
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
        return Err(AppError::field("id_mode", "Must be 'auto' or 'user'"));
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
                return Err(AppError::field(
                    "code_prefix",
                    "Must start with an uppercase letter",
                ));
            }
            if !prefix_regex.is_match(prefix) {
                return Err(AppError::field(
                    "code_prefix",
                    "Must be 2-10 uppercase letters/numbers, starting with a letter",
                ));
            }
            prefix.to_string()
        }
        // Tables using the team's own IDs never show the prefix, so pick a free one
        None if id_mode == ID_MODE_USER => derive_code_prefix(&pool, &input.name).await?,
        None => {
            return Err(AppError::field(
                "code_prefix",
                "Required when the table generates its own IDs",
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
                return AppError::field("name", "Name already exists");
            }
            if db_err.constraint() == Some("item_types_code_prefix_key") {
                return AppError::field("code_prefix", "Code prefix already exists");
            }
            if db_err.constraint() == Some("item_types_slug_key") {
                return AppError::field("name", "A similar name already exists");
            }
        }
        AppError::Database(e)
    })?;

    insert_outbox(
        &mut tx,
        "item_type",
        id,
        "ITEM_TYPE_CREATED",
        serde_json::json!({ "name": input.name, "slug": slug, "id_mode": id_mode }),
    )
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
        owner_user_id: None,
        owner_group_id: None,
    };

    Ok(Json(ItemTypeWithFields {
        item_type,
        fields,
        item_count: 0,
    }))
}

pub async fn create_field(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    Path(slug): Path<String>,
    Query(dq): DraftParam,
    actor: Actor,
    Json(input): Json<CreateFieldDefinition>,
) -> AppResult<Json<FieldWithViolations>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    crate::windchill::ensure_writable(&item_type)?;
    let op = TableOp::AddField {
        id: Uuid::now_v7(),
        input,
    };
    let written = table::write(&pool, policy, &dq, item_type.id, &actor, op).await?;
    Ok(Json(written.fields.into_iter().next().ok_or_else(
        || AppError::Internal(anyhow::anyhow!("column was not added")),
    )?))
}

/// Add a column at the end of the table (in the caller's transaction); the
/// first text column becomes the table's label when none is set.
pub(crate) async fn add_field_tx(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    input: CreateFieldDefinition,
    id: Uuid,
) -> AppResult<FieldDefinition> {
    let (max_order, label_field_key): (Option<i32>, Option<String>) = sqlx::query_as(
        "SELECT (SELECT MAX(display_order) FROM field_definitions WHERE item_type_id = $1), \
                (SELECT label_field_key FROM item_types WHERE id = $1)",
    )
    .bind(item_type_id)
    .fetch_one(&mut *conn)
    .await?;
    let display_order = input
        .display_order
        .unwrap_or_else(|| max_order.unwrap_or(-1) + 1);

    let field = create_field_with_id(conn, item_type_id, input, display_order, id).await?;

    // Update label_field_key if this is the first text field and none is set
    if label_field_key.is_none() && field.data_type == "text" {
        sqlx::query("UPDATE item_types SET label_field_key = $1 WHERE id = $2")
            .bind(&field.key)
            .bind(item_type_id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(field)
}

/// Change a field's rules or required flag. Rules may be added over data
/// that breaks them (the response counts the violations); turning off
/// "allow multiple" while records hold several links is a 409.
pub async fn update_field(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    Path((slug, field_id)): Path<(String, Uuid)>,
    Query(dq): DraftParam,
    actor: Actor,
    Json(input): Json<UpdateFieldDefinition>,
) -> AppResult<Json<FieldWithViolations>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    crate::windchill::ensure_writable(&item_type)?;
    let op = TableOp::UpdateField { field_id, input };
    let written = table::write(&pool, policy, &dq, item_type.id, &actor, op).await?;
    Ok(Json(written.fields.into_iter().next().ok_or_else(
        || AppError::Internal(anyhow::anyhow!("column was not changed")),
    )?))
}

/// [`update_field`] in the caller's transaction.
pub(crate) async fn update_field_tx(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    field_id: Uuid,
    input: UpdateFieldDefinition,
) -> AppResult<FieldDefinition> {
    let field = sqlx::query_as::<_, FieldDefinition>(&format!(
        "SELECT {} FROM field_definitions WHERE id = $1 AND item_type_id = $2 FOR UPDATE",
        FIELD_COLUMNS
    ))
    .bind(field_id)
    .bind(item_type_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| AppError::NotFound("Field not found".to_string()))?;

    if field.is_computed() && input.is_required == Some(true) {
        return Err(AppError::field(
            "is_required",
            "Computed columns cannot be required",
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
                item_type_id,
                &mut *conn,
            )
            .await?
        }
        None => field.config.clone(),
    };
    if field.data_type == "record_link"
        && config.get("target_item_type_id") != field.config.get("target_item_type_id")
    {
        return Err(AppError::field(
            "config",
            "A link column's target table cannot be changed",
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
        .bind(item_type_id)
        .bind(&field.key)
        .fetch_optional(&mut *conn)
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
        .execute(&mut *conn)
        .await?;

    insert_outbox(
        &mut *conn,
        "item_type",
        item_type_id,
        "FIELD_UPDATED",
        serde_json::json!({ "field_key": field.key, "config": config, "is_required": is_required }),
    )
    .await?;
    Ok(FieldDefinition {
        config,
        is_required,
        ..field
    })
}

pub(crate) async fn create_field_internal(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    input: CreateFieldDefinition,
    display_order: i32,
) -> AppResult<FieldDefinition> {
    create_field_with_id(conn, item_type_id, input, display_order, Uuid::now_v7()).await
}

/// [`create_field_internal`] with a chosen id (a design draft keeps the id it
/// first gave a new column, so later edits in the draft can name it).
pub(crate) async fn create_field_with_id(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    input: CreateFieldDefinition,
    display_order: i32,
    id: Uuid,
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
        return Err(AppError::field(
            "name",
            format!("'{}' is a reserved field name", key),
        ));
    }

    let key_regex = regex::Regex::new(r"^[a-z][a-z0-9_]{0,62}$").unwrap();
    if !key_regex.is_match(&key) {
        return Err(AppError::field("name", "Invalid field name format"));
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
        "date",
        "formula",
    ];
    if !valid_types.contains(&input.data_type.as_str()) {
        return Err(AppError::field(
            "data_type",
            format!(
                "Invalid data type. Must be one of: {}",
                valid_types.join(", ")
            ),
        ));
    }

    // Validate is_required not allowed on lookup
    if (input.data_type == "lookup" || input.data_type == "formula") && input.is_required {
        return Err(AppError::field(
            "is_required",
            "Computed columns cannot be required",
        ));
    }

    // Validate config based on data_type
    let config = schema_validator::validate_field_config(
        &input.data_type,
        &input.config,
        item_type_id,
        &mut *conn,
    )
    .await?;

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
    .execute(&mut *conn)
    .await
    .map_err(|e| {
        if let sqlx::Error::Database(ref db_err) = e {
            if db_err.constraint() == Some("field_definitions_item_type_id_key_key") {
                return AppError::field("name", "A field with this name already exists");
            }
        }
        AppError::Database(e)
    })?;

    insert_outbox(
        conn,
        "item_type",
        item_type_id,
        "FIELD_ADDED",
        serde_json::json!({ "field_key": key, "data_type": input.data_type }),
    )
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
    Extension(policy): Extension<DesignPolicy>,
    Path((slug, field_id)): Path<(String, Uuid)>,
    Query(dq): DraftParam,
    actor: Actor,
) -> AppResult<axum::http::StatusCode> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    crate::windchill::ensure_writable(&item_type)?;
    let op = TableOp::DeleteField { field_id };
    table::write(&pool, policy, &dq, item_type.id, &actor, op).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// Remove a column (in the caller's transaction): refused (409) while records
/// hold values or links in it, or a lookup or calculated column uses it. The
/// checks and the delete run under the table's lock, so a create or import
/// can't add a value in between.
pub(crate) async fn delete_field_tx(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    field_id: Uuid,
) -> AppResult<FieldDefinition> {
    crate::data_quality::lock_item_type(conn, item_type_id).await?;

    let field = sqlx::query_as::<_, FieldDefinition>(&format!(
        "SELECT {} FROM field_definitions WHERE id = $1 AND item_type_id = $2 FOR UPDATE",
        FIELD_COLUMNS
    ))
    .bind(field_id)
    .bind(item_type_id)
    .fetch_optional(&mut *conn)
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
    .bind(item_type_id)
    .bind(&field.key)
    .fetch_one(&mut *conn)
    .await?;

    if has_values {
        return Err(AppError::Conflict(
            "Cannot delete column: some records have values in it".to_string(),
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
    .bind(item_type_id)
    .bind(&field.key)
    .fetch_one(&mut *conn)
    .await?;

    if has_links {
        return Err(AppError::Conflict(
            "Cannot delete column: some records link through it".to_string(),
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
    .bind(item_type_id)
    .bind(item_type_id)
    .fetch_one(&mut *conn)
    .await?;

    if has_lookups {
        return Err(AppError::Conflict(
            "Cannot delete column: a lookup column uses it".to_string(),
        ));
    }

    let formula: Option<String> = sqlx::query_scalar(
        r#"SELECT name FROM field_definitions
           WHERE item_type_id = $1 AND data_type = 'formula' AND config->'refs' ? $2
           LIMIT 1"#,
    )
    .bind(item_type_id)
    .bind(&field.key)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(name) = formula {
        return Err(AppError::Conflict(format!(
            "Cannot delete column: the calculated column '{}' uses it",
            name
        )));
    }

    sqlx::query("DELETE FROM field_definitions WHERE id = $1")
        .bind(field.id)
        .execute(&mut *conn)
        .await?;

    insert_outbox(
        &mut *conn,
        "item_type",
        item_type_id,
        "FIELD_REMOVED",
        serde_json::json!({ "field_key": field.key }),
    )
    .await?;

    Ok(field)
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

pub(crate) fn to_key(name: &str) -> String {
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
