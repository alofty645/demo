//! Check (dry run) or commit a parsed sheet into a table. Rows go through
//! the same rules as the API: types, column rules, unique values, required
//! fields, team IDs and links. Each row is written in its own savepoint so a
//! bad row is skipped without undoing the others; a dry run rolls the whole
//! transaction back.

use std::collections::{BTreeMap, HashMap};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::parse::{CellValue, ParsedSheet};
use crate::actor::Actor;
use crate::audit::{insert_import_audit, insert_outbox};
use crate::data_quality;
use crate::error::{AppError, AppResult};
use crate::graph_engine;
use crate::models::*;
use crate::routes::items::crud::{merge_properties, save_item_properties, validate_user_item_code};
use crate::routes::items::hydrate::{
    build_search_text, get_fields_for_type, get_item_type_by_slug, load_item_for_update,
};
use crate::schema_validator;

#[derive(Debug, Deserialize)]
pub struct ImportOptions {
    /// The spreadsheet column holding each record's ID.
    pub id_column: Option<String>,
    /// Spreadsheet column → field key; null or missing = ignore the column.
    #[serde(default)]
    pub mapping: HashMap<String, Option<String>>,
    /// Update Draft records whose ID matches instead of reporting duplicates.
    #[serde(default)]
    pub update_existing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowStatus {
    Ok,
    Error,
    Duplicate,
    Updated,
}

#[derive(Debug, Serialize)]
pub struct RowResult {
    pub row_number: usize,
    pub status: RowStatus,
    pub item_code: Option<String>,
    pub errors: BTreeMap<String, String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Summary {
    pub ok: usize,
    pub error: usize,
    pub duplicate: usize,
    pub updated: usize,
}

#[derive(Debug, Serialize)]
pub struct ImportResult {
    pub batch_id: Uuid,
    pub summary: Summary,
    pub rows: Vec<RowResult>,
}

fn options_error(key: &str, message: String) -> AppError {
    AppError::Validation(HashMap::from([(key.to_string(), message)]))
}

/// Records of a link's target table, findable by ID or label.
struct LinkTargets {
    table_name: String,
    by_code: HashMap<String, Uuid>,
    by_label: HashMap<String, Vec<Uuid>>,
}

impl LinkTargets {
    async fn load(pool: &PgPool, field: &FieldDefinition) -> AppResult<Self> {
        let type_id = field
            .config
            .get("target_item_type_id")
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| options_error(&field.key, "Invalid field configuration".into()))?;
        let (table_name, label_key): (String, Option<String>) =
            sqlx::query_as("SELECT name, label_field_key FROM item_types WHERE id = $1")
                .bind(type_id)
                .fetch_one(pool)
                .await?;
        let rows: Vec<(Uuid, String, Option<String>)> = sqlx::query_as(
            r#"SELECT id, item_code, properties ->> $2 FROM items
               WHERE item_type_id = $1 AND is_latest = true AND lifecycle_state <> 'Obsolete'"#,
        )
        .bind(type_id)
        .bind(label_key.unwrap_or_default())
        .fetch_all(pool)
        .await?;

        let mut by_code = HashMap::new();
        let mut by_label: HashMap<String, Vec<Uuid>> = HashMap::new();
        for (id, code, label) in rows {
            by_code.insert(normalize(&code), id);
            if let Some(label) = label.filter(|l| !l.trim().is_empty()) {
                by_label.entry(normalize(&label)).or_default().push(id);
            }
        }
        Ok(Self {
            table_name,
            by_code,
            by_label,
        })
    }

    /// Match one cell value: the record's ID first, then its label.
    fn find(&self, value: &str) -> Result<Uuid, String> {
        let key = normalize(value);
        if let Some(id) = self.by_code.get(&key) {
            return Ok(*id);
        }
        match self.by_label.get(&key).map(|v| v.as_slice()) {
            Some([id]) => Ok(*id),
            Some(_) => Err(format!(
                "Several {} are called '{}'; use the ID instead",
                self.table_name,
                value.trim()
            )),
            None => Err(format!("No {} called '{}'", self.table_name, value.trim())),
        }
    }
}

fn normalize(s: &str) -> String {
    s.trim().to_lowercase()
}

/// A cell as the JSON value a field expects; type errors carry the API's wording.
fn cell_to_value(cell: &CellValue, field: &FieldDefinition) -> Result<Value, String> {
    match field.data_type.as_str() {
        "number" | "unit_number" => cell
            .as_number()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .ok_or_else(|| "Must be a number".to_string()),
        "boolean" => cell
            .as_bool()
            .map(Value::Bool)
            .ok_or_else(|| "Must be yes or no".to_string()),
        "date" => crate::dates::parse_date(&cell.as_text())
            .map(|d| Value::String(crate::dates::format_date(d)))
            .ok_or_else(|| "Must be a date, like 2027-03-31 or 31/03/2027".to_string()),
        "enum" => {
            let text = cell.as_text();
            let canonical = field
                .config
                .get("options")
                .and_then(|o| o.as_array())
                .and_then(|opts| {
                    opts.iter()
                        .filter_map(|o| o.as_str())
                        .find(|o| normalize(o) == normalize(&text))
                })
                .map(str::to_string);
            Ok(Value::String(canonical.unwrap_or(text)))
        }
        _ => Ok(Value::String(cell.as_text())),
    }
}

/// Split a link cell: multi-record fields take a list separated by `,` or `;`.
fn link_values(cell: &CellValue, field: &FieldDefinition) -> Vec<String> {
    let text = cell.as_text();
    if graph_engine::allows_multiple(field) {
        text.split([',', ';'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        vec![text]
    }
}

/// A row that passed the in-memory checks and is ready to write.
struct PreparedRow {
    item_code: Option<String>,
    existing: Option<Uuid>,
    properties: Map<String, Value>,
    links: Vec<(usize, Vec<Uuid>)>,
}

/// Most Windchill numbers one import looks up that aren't mirrored yet.
const MAX_WINDCHILL_LOOKUPS: usize = 500;

/// Before link cells are matched: numbers in a column that links to a
/// Windchill table, and aren't mirrored yet, are read from Windchill so they
/// match like any other record. Mirrored records are a read-only copy, not the
/// team's data, so a dry run creates them too. Numbers Windchill doesn't know
/// stay unmatched and become row errors as usual.
async fn mirror_windchill_numbers(
    pool: &PgPool,
    wc: &crate::windchill::WindchillClient,
    sheet: &ParsedSheet,
    col: usize,
    field: &FieldDefinition,
) -> AppResult<()> {
    let Some(type_id) = field
        .config
        .get("target_item_type_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
    else {
        return Ok(());
    };
    let item_type = crate::routes::items::hydrate::load_item_type(pool, type_id).await?;
    let Some(kind) = crate::windchill::table_kind(&item_type) else {
        return Ok(());
    };
    let known: Vec<String> = sqlx::query_scalar(
        "SELECT lower(item_code) FROM items WHERE item_type_id = $1 AND is_latest",
    )
    .bind(type_id)
    .fetch_all(pool)
    .await?;
    let known: std::collections::HashSet<String> = known.into_iter().collect();
    let mut wanted: Vec<String> = Vec::new();
    for row in &sheet.rows {
        let Some(cell) = row.get(col) else { continue };
        for value in link_values(cell, field) {
            let value = value.trim().to_string();
            if !value.is_empty()
                && crate::windchill::client::valid_number(&value)
                && !known.contains(&value.to_lowercase())
                && !wanted.iter().any(|w| w.eq_ignore_ascii_case(&value))
            {
                wanted.push(value);
            }
        }
    }
    for number in wanted.into_iter().take(MAX_WINDCHILL_LOOKUPS) {
        match crate::windchill::mirror::resolve(pool, wc, kind, &number).await {
            Ok(_) | Err(AppError::NotFound(_)) | Err(AppError::Validation(_)) => {}
            // Windchill down: say so, rather than reporting every row as unmatched
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub async fn run_import(
    pool: &PgPool,
    actor: &Actor,
    slug: &str,
    sheet: &ParsedSheet,
    options: &ImportOptions,
    dry_run: bool,
    windchill: Option<&crate::windchill::WindchillClient>,
) -> AppResult<ImportResult> {
    let item_type = get_item_type_by_slug(pool, slug).await?;
    crate::windchill::ensure_writable(&item_type)?;
    let fields = get_fields_for_type(pool, item_type.id).await?;
    let user_ids = item_type.id_mode == ID_MODE_USER;

    // Resolve the mapping to (column index, field index)
    let column = |header: &str| sheet.headers.iter().position(|h| h == header);
    let mut mapped: Vec<(usize, usize)> = Vec::new();
    for (header, key) in &options.mapping {
        let Some(key) = key.as_deref().filter(|k| !k.is_empty()) else {
            continue;
        };
        let col = column(header).ok_or_else(|| {
            options_error("mapping", format!("Column '{}' is not in the file", header))
        })?;
        let field_index = fields
            .iter()
            .position(|f| f.key == key)
            .ok_or_else(|| options_error("mapping", format!("No column called '{}'", key)))?;
        if fields[field_index].data_type == "lookup" {
            return Err(options_error(
                "mapping",
                format!(
                    "{} is computed and cannot be imported",
                    fields[field_index].name
                ),
            ));
        }
        if mapped.iter().any(|(_, f)| *f == field_index) {
            return Err(options_error(
                "mapping",
                format!("Two columns go into {}", fields[field_index].name),
            ));
        }
        mapped.push((col, field_index));
    }
    mapped.sort();

    let id_col = match options.id_column.as_deref().filter(|c| !c.is_empty()) {
        Some(header) => Some(column(header).ok_or_else(|| {
            options_error(
                "id_column",
                format!("Column '{}' is not in the file", header),
            )
        })?),
        None if user_ids => {
            return Err(options_error(
                "id_column",
                "Pick the column that holds each record's ID".into(),
            ))
        }
        None => None,
    };

    let mut targets: HashMap<usize, LinkTargets> = HashMap::new();
    for (col, fi) in &mapped {
        if let (Some(wc), "record_link") = (windchill, fields[*fi].data_type.as_str()) {
            mirror_windchill_numbers(pool, wc, sheet, *col, &fields[*fi]).await?;
        }
        if fields[*fi].data_type == "record_link" {
            targets.insert(*fi, LinkTargets::load(pool, &fields[*fi]).await?);
        }
    }

    let batch_id = Uuid::now_v7();
    let now = Utc::now();
    let mut tx = pool.begin().await?;
    // A commit holds the table's lock so unique values and IDs can't race; a
    // dry run is rolled back anyway, so it doesn't block other people's edits
    if !dry_run {
        data_quality::lock_item_type(&mut tx, item_type.id).await?;
    }

    // Latest revision of every record in the table, by ID, read under the lock
    let existing: HashMap<String, (Uuid, String)> = sqlx::query_as::<_, (String, Uuid, String)>(
        "SELECT item_code, id, lifecycle_state FROM items WHERE item_type_id = $1 AND is_latest = true",
    )
    .bind(item_type.id)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|(code, id, state)| (code, (id, state)))
    .collect();

    let mut summary = Summary::default();
    let mut results = Vec::with_capacity(sheet.rows.len());
    // First imported row for each ID and each unique (field, value)
    let mut seen_codes: HashMap<String, usize> = HashMap::new();
    let mut seen_unique: HashMap<(usize, String), usize> = HashMap::new();

    // Values of unique columns already in the table (latest, non-Obsolete),
    // read once under the lock rather than queried per row
    let mut used_unique: HashMap<(usize, String), String> = HashMap::new();
    if fields.iter().any(data_quality::is_unique) {
        let rows: Vec<(String, Value)> = sqlx::query_as(
            r#"SELECT item_code, properties FROM items
               WHERE item_type_id = $1 AND is_latest = true AND lifecycle_state <> 'Obsolete'
               ORDER BY item_code"#,
        )
        .bind(item_type.id)
        .fetch_all(&mut *tx)
        .await?;
        for (code, props) in rows {
            for (fi, field) in fields.iter().enumerate() {
                if !data_quality::is_unique(field) {
                    continue;
                }
                if let Some(v) = props.get(&field.key).filter(|v| !v.is_null()) {
                    used_unique
                        .entry((fi, unique_key(v)))
                        .or_insert_with(|| code.clone());
                }
            }
        }
    }

    for (index, cells) in sheet.rows.iter().enumerate() {
        let row_number = sheet.row_numbers[index];
        let mut errors: BTreeMap<String, String> = BTreeMap::new();
        let mut duplicate = false;

        let code = id_col.map(|c| cells[c].as_text()).filter(|c| !c.is_empty());

        // Identity: the record this row is, if any
        let mut existing_id = None;
        match &code {
            None if user_ids => {
                errors.insert("item_code".into(), "Enter the record's ID".into());
            }
            None => {}
            Some(code) => {
                if user_ids {
                    if let Err(AppError::Validation(e)) = validate_user_item_code(code) {
                        errors.extend(e);
                    }
                }
                if let Some(first) = seen_codes.get(code) {
                    duplicate = true;
                    errors.insert("item_code".into(), format!("Same ID as row {}", first));
                } else if let Some((id, state)) = existing.get(code) {
                    if !options.update_existing {
                        duplicate = true;
                        errors.insert("item_code".into(), format!("{} already exists", code));
                    } else if state != LIFECYCLE_DRAFT {
                        errors.insert(
                            "item_code".into(),
                            format!(
                                "{} is {}; create a new revision first.",
                                code,
                                state_label(state)
                            ),
                        );
                    } else {
                        existing_id = Some(*id);
                    }
                }
            }
        }
        if !errors.is_empty() {
            push_result(
                &mut results,
                &mut summary,
                row_number,
                code,
                errors,
                duplicate,
            );
            continue;
        }

        // Values
        let mut raw = Map::new();
        let mut links = Vec::new();
        for (col, fi) in &mapped {
            let field = &fields[*fi];
            let cell = &cells[*col];
            if cell.is_empty() {
                continue;
            }
            if field.data_type == "record_link" {
                let lookup = &targets[fi];
                let mut ids = Vec::new();
                for value in link_values(cell, field) {
                    match lookup.find(&value) {
                        Ok(id) if !ids.contains(&id) => ids.push(id),
                        Ok(_) => {}
                        Err(msg) => {
                            errors.entry(field.key.clone()).or_insert(msg);
                        }
                    }
                }
                links.push((*fi, ids));
                continue;
            }
            match cell_to_value(cell, field) {
                Ok(v) => {
                    raw.insert(field.key.clone(), v);
                }
                Err(msg) => {
                    errors.insert(field.key.clone(), msg);
                }
            }
        }
        let properties = match schema_validator::validate_properties(
            &Value::Object(raw.clone()),
            &fields,
            existing_id.is_none(),
        ) {
            Ok(v) => v.as_object().cloned().unwrap_or_default(),
            Err(AppError::Validation(e)) => {
                errors.extend(e);
                Map::new()
            }
            Err(e) => return Err(e),
        };

        // Required values (records being updated may already hold them)
        for (fi, field) in fields.iter().enumerate() {
            if !field.is_required || field.data_type == "lookup" || errors.contains_key(&field.key)
            {
                continue;
            }
            let present = if field.data_type == "record_link" {
                links.iter().any(|(f, ids)| *f == fi && !ids.is_empty())
                    || match existing_id {
                        Some(id) => has_links(pool, id, &field.key).await?,
                        None => false,
                    }
            } else {
                raw.contains_key(&field.key)
                    || match existing_id {
                        Some(id) => has_property(pool, id, &field.key).await?,
                        None => false,
                    }
            };
            if !present {
                errors.insert(field.key.clone(), "Required".into());
            }
        }

        // Unique values repeated earlier in the file or already in the table
        for (fi, field) in fields.iter().enumerate() {
            if !data_quality::is_unique(field) {
                continue;
            }
            if let Some(v) = properties.get(&field.key) {
                if let Some(first) = seen_unique.get(&(fi, unique_key(v))) {
                    duplicate = true;
                    errors.insert(field.key.clone(), format!("Same value as row {}", first));
                } else if existing_id.is_none() {
                    // Updates check their changed values in merge_properties
                    if let Some(owner) = used_unique.get(&(fi, unique_key(v))) {
                        duplicate = true;
                        errors.insert(field.key.clone(), format!("Already used by {}", owner));
                    }
                }
            }
        }

        if !errors.is_empty() {
            push_result(
                &mut results,
                &mut summary,
                row_number,
                code,
                errors,
                duplicate,
            );
            continue;
        }

        let prepared = PreparedRow {
            item_code: code.clone(),
            existing: existing_id,
            properties,
            links,
        };
        let mut savepoint = sqlx::Connection::begin(&mut *tx).await?;
        match write_row(
            &mut savepoint,
            actor,
            &item_type,
            &fields,
            &prepared,
            batch_id,
            now,
        )
        .await
        {
            Ok(written_code) => {
                savepoint.commit().await?;
                // The file's own ID (auto tables generate a different one)
                if let Some(code) = &code {
                    seen_codes.insert(code.clone(), row_number);
                }
                seen_codes.insert(written_code.clone(), row_number);
                for (fi, field) in fields.iter().enumerate() {
                    if let Some(v) = prepared.properties.get(&field.key) {
                        if data_quality::is_unique(field) {
                            seen_unique.insert((fi, unique_key(v)), row_number);
                        }
                    }
                }
                let status = if prepared.existing.is_some() {
                    summary.updated += 1;
                    RowStatus::Updated
                } else {
                    summary.ok += 1;
                    RowStatus::Ok
                };
                results.push(RowResult {
                    row_number,
                    status,
                    item_code: Some(written_code),
                    errors: BTreeMap::new(),
                });
            }
            Err(AppError::Validation(e)) => {
                savepoint.rollback().await?;
                // A clash with a record already in the table is a duplicate
                let dup = e.values().all(|m| m.starts_with("Already used by"));
                push_result(
                    &mut results,
                    &mut summary,
                    row_number,
                    code,
                    e.into_iter().collect(),
                    dup,
                );
            }
            Err(e) => return Err(e),
        }
    }

    if dry_run {
        tx.rollback().await?;
    } else {
        tx.commit().await?;
    }

    Ok(ImportResult {
        batch_id,
        summary,
        rows: results,
    })
}

fn push_result(
    results: &mut Vec<RowResult>,
    summary: &mut Summary,
    row_number: usize,
    item_code: Option<String>,
    errors: BTreeMap<String, String>,
    duplicate: bool,
) {
    let status = if duplicate {
        summary.duplicate += 1;
        RowStatus::Duplicate
    } else {
        summary.error += 1;
        RowStatus::Error
    };
    results.push(RowResult {
        row_number,
        status,
        item_code,
        errors,
    });
}

fn state_label(state: &str) -> &str {
    if state == LIFECYCLE_IN_REVIEW {
        "In Review"
    } else {
        state
    }
}

/// Comparable form of a value; numbers compare by value (5 == 5.0).
fn unique_key(v: &Value) -> String {
    match v {
        Value::Number(n) => n.as_f64().map(|f| f.to_string()).unwrap_or_default(),
        _ => v.to_string(),
    }
}

async fn has_links(pool: &PgPool, item_id: Uuid, field_key: &str) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM item_links WHERE source_item_id = $1 AND source_field_key = $2)",
    )
    .bind(item_id)
    .bind(field_key)
    .fetch_one(pool)
    .await?)
}

async fn has_property(pool: &PgPool, item_id: Uuid, field_key: &str) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce(properties -> $2 IS NOT NULL AND properties -> $2 <> 'null', false) FROM items WHERE id = $1",
    )
    .bind(item_id)
    .bind(field_key)
    .fetch_one(pool)
    .await?)
}

/// Create or update one record with its IMPORT audit row, links and
/// outbox event. Returns the record's ID.
async fn write_row(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: &Actor,
    item_type: &ItemType,
    fields: &[FieldDefinition],
    row: &PreparedRow,
    batch_id: Uuid,
    now: chrono::DateTime<Utc>,
) -> AppResult<String> {
    match row.existing {
        Some(id) => update_row(tx, actor, fields, row, id, batch_id, now).await,
        None => create_row(&mut *tx, actor, item_type, fields, row, batch_id, now).await,
    }
}

async fn create_row(
    conn: &mut PgConnection,
    actor: &Actor,
    item_type: &ItemType,
    fields: &[FieldDefinition],
    row: &PreparedRow,
    batch_id: Uuid,
    now: chrono::DateTime<Utc>,
) -> AppResult<String> {
    let item_code = match (&row.item_code, item_type.id_mode.as_str()) {
        (Some(code), ID_MODE_USER) => code.clone(),
        _ => {
            let next: i32 = sqlx::query_scalar(
                "UPDATE item_types SET next_item_number = next_item_number + 1 WHERE id = $1 RETURNING next_item_number - 1",
            )
            .bind(item_type.id)
            .fetch_one(&mut *conn)
            .await?;
            format!("{}-{:03}", item_type.code_prefix, next)
        }
    };

    // Unique values were checked against the table and the file before this
    // row was written (run_import holds the table lock on a commit)
    let properties = Value::Object(row.properties.clone());
    let id = Uuid::now_v7();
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
    .bind(build_search_text(&item_code, "A", &properties))
    .bind(&actor.name)
    .bind(actor.id)
    .bind(now)
    .execute(&mut *conn)
    .await?;

    insert_import_audit(&mut *conn, actor, id, None, Some(properties), batch_id, now).await?;
    for (fi, targets) in &row.links {
        graph_engine::create_links_for_field(&mut *conn, actor, id, &fields[*fi], targets, now)
            .await?;
    }
    insert_outbox(
        &mut *conn,
        "item",
        id,
        "ITEM_CREATED",
        serde_json::json!({ "item_code": item_code, "item_type_id": item_type.id, "import_batch_id": batch_id }),
    )
    .await?;
    Ok(item_code)
}

async fn update_row(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: &Actor,
    fields: &[FieldDefinition],
    row: &PreparedRow,
    id: Uuid,
    batch_id: Uuid,
    now: chrono::DateTime<Utc>,
) -> AppResult<String> {
    let item = load_item_for_update(tx, id).await?;
    if item.lifecycle_state != LIFECYCLE_DRAFT {
        return Err(options_error(
            "item_code",
            format!(
                "{} is {}; create a new revision first.",
                item.item_code,
                state_label(&item.lifecycle_state)
            ),
        ));
    }

    let edit = merge_properties(
        &mut *tx,
        &item,
        fields,
        &Value::Object(row.properties.clone()),
    )
    .await?;
    let mut changed = !edit.changes.is_empty();
    for (fi, targets) in &row.links {
        if graph_engine::create_links_for_field(tx, actor, id, &fields[*fi], targets, now).await? {
            changed = true;
        }
    }
    if changed {
        let old: Map<String, Value> = edit
            .changes
            .iter()
            .map(|(k, old, _)| (k.clone(), old.clone().unwrap_or(Value::Null)))
            .collect();
        let new: Map<String, Value> = edit
            .changes
            .iter()
            .map(|(k, _, new)| (k.clone(), new.clone().unwrap_or(Value::Null)))
            .collect();
        insert_import_audit(
            tx,
            actor,
            id,
            Some(Value::Object(old)),
            Some(Value::Object(new)),
            batch_id,
            now,
        )
        .await?;
        save_item_properties(
            tx,
            &item,
            &Value::Object(edit.merged),
            &item.classification,
            now,
        )
        .await?;
    }
    Ok(item.item_code)
}

/// The problem rows as CSV: the file's own columns plus `error`, ready to
/// fix in Excel and import again. Starts with a BOM so Excel reads UTF-8.
pub fn problems_csv(
    sheet: &ParsedSheet,
    result: &ImportResult,
    fields: &[FieldDefinition],
    id_column: Option<&str>,
) -> AppResult<Vec<u8>> {
    let names: HashMap<&str, &str> = fields
        .iter()
        .map(|f| (f.key.as_str(), f.name.as_str()))
        .collect();
    let mut writer = csv::Writer::from_writer(vec![0xEF, 0xBB, 0xBF]);
    let mut header = sheet.headers.clone();
    header.push("error".into());
    writer
        .write_record(&header)
        .map_err(|e| AppError::Internal(e.into()))?;
    for (index, row) in result.rows.iter().enumerate() {
        if !matches!(row.status, RowStatus::Error | RowStatus::Duplicate) {
            continue;
        }
        let mut record: Vec<String> = sheet.rows[index].iter().map(|c| c.as_text()).collect();
        let message = row
            .errors
            .iter()
            .map(|(key, msg)| {
                let name = if key == "item_code" {
                    id_column.unwrap_or("ID")
                } else {
                    names.get(key.as_str()).copied().unwrap_or(key)
                };
                format!("{}: {}", name, msg)
            })
            .collect::<Vec<_>>()
            .join("; ");
        record.push(message);
        writer
            .write_record(&record)
            .map_err(|e| AppError::Internal(e.into()))?;
    }
    writer
        .into_inner()
        .map_err(|e| AppError::Internal(anyhow::anyhow!(e.to_string())))
}
