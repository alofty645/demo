//! Column-rule checks that need the database: the `unique` rule on writes,
//! and a scan for existing records that break a table's rules (used when a
//! rule is added to a column with data, and by the data quality dashboard).

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::models::{FieldDefinition, Item, FIELD_COLUMNS, ITEM_COLUMNS};
use crate::schema_validator::{check_range, compile_pattern};

/// Whether a field carries the `unique` rule.
pub fn is_unique(field: &FieldDefinition) -> bool {
    field
        .config
        .get("unique")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Lock the table's row so concurrent writes that check `unique` (or a new
/// user-chosen ID) run one after another inside their transactions.
///
/// `FOR NO KEY UPDATE`, not `FOR UPDATE`: it still serialises these writers,
/// but doesn't wait on the `FOR KEY SHARE` lock that every insert into `items`
/// takes on its table through the foreign key. With `FOR UPDATE`, a running
/// import dry run (which inserts, then rolls back) held up every new record in
/// its table for as long as it ran.
pub async fn lock_item_type(conn: &mut PgConnection, item_type_id: Uuid) -> AppResult<()> {
    sqlx::query("SELECT id FROM item_types WHERE id = $1 FOR NO KEY UPDATE")
        .bind(item_type_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Fail with 422 `"Already used by {item_code}"` if another record's latest,
/// non-Obsolete revision already has `value` in `field_key`.
/// `exclude_item_code` skips the record being edited.
pub async fn check_unique(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    field_key: &str,
    value: &Value,
    exclude_item_code: Option<&str>,
) -> AppResult<()> {
    if value.is_null() {
        return Ok(());
    }
    let used_by: Option<String> = sqlx::query_scalar(
        r#"SELECT item_code FROM items
           WHERE item_type_id = $1 AND is_latest = true AND lifecycle_state <> 'Obsolete'
             AND properties -> $2 = $3
             AND ($4::text IS NULL OR item_code <> $4)
           ORDER BY item_code LIMIT 1"#,
    )
    .bind(item_type_id)
    .bind(field_key)
    .bind(value)
    .bind(exclude_item_code)
    .fetch_optional(conn)
    .await?;

    match used_by {
        Some(code) => Err(AppError::Validation(HashMap::from([(
            field_key.to_string(),
            format!("Already used by {}", code),
        )]))),
        None => Ok(()),
    }
}

/// Run `check_unique` for every unique field among `keys`, reporting all
/// clashes at once.
pub async fn check_unique_fields(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    fields: &[FieldDefinition],
    properties: &serde_json::Map<String, Value>,
    keys: &[String],
    exclude_item_code: Option<&str>,
) -> AppResult<()> {
    let mut errors = HashMap::new();
    for field in fields
        .iter()
        .filter(|f| is_unique(f) && keys.contains(&f.key))
    {
        let Some(value) = properties.get(&field.key) else {
            continue;
        };
        match check_unique(
            &mut *conn,
            item_type_id,
            &field.key,
            value,
            exclude_item_code,
        )
        .await
        {
            Ok(()) => {}
            Err(AppError::Validation(e)) => errors.extend(e),
            Err(e) => return Err(e),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(AppError::Validation(errors))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ViolationKind {
    MissingRequired,
    Duplicate,
    OutOfRange,
    PatternMismatch,
    ObsoleteLink,
}

#[derive(Debug, Clone, Serialize)]
pub struct Violation {
    pub item_id: Uuid,
    pub item_code: String,
    pub field_key: String,
    pub kind: ViolationKind,
}

/// Every rule violation among the table's latest, non-Obsolete records.
pub async fn find_violations(pool: &PgPool, item_type_id: Uuid) -> AppResult<Vec<Violation>> {
    let mut conn = pool.acquire().await?;
    find_violations_conn(&mut conn, item_type_id).await
}

/// [`find_violations`] on a connection (sees a transaction's uncommitted
/// changes, e.g. a design draft applied in a savepoint).
pub async fn find_violations_conn(
    conn: &mut PgConnection,
    item_type_id: Uuid,
) -> AppResult<Vec<Violation>> {
    let fields = sqlx::query_as::<_, FieldDefinition>(&format!(
        "SELECT {} FROM field_definitions WHERE item_type_id = $1 ORDER BY display_order, name",
        FIELD_COLUMNS
    ))
    .bind(item_type_id)
    .fetch_all(&mut *conn)
    .await?;

    let items = sqlx::query_as::<_, Item>(&format!(
        "SELECT {} FROM items WHERE item_type_id = $1 AND is_latest = true \
         AND lifecycle_state <> 'Obsolete' ORDER BY item_code",
        ITEM_COLUMNS
    ))
    .bind(item_type_id)
    .fetch_all(&mut *conn)
    .await?;

    // (source item, field) pairs that hold at least one link, and those
    // pointing at an Obsolete record
    let link_rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        r#"SELECT l.source_item_id, l.source_field_key, t.lifecycle_state
           FROM item_links l
           JOIN items s ON s.id = l.source_item_id
           JOIN items t ON t.id = l.target_item_id
           WHERE s.item_type_id = $1 AND s.is_latest = true"#,
    )
    .bind(item_type_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut has_link: HashSet<(Uuid, &str)> = HashSet::new();
    let mut obsolete_link: HashSet<(Uuid, &str)> = HashSet::new();
    for (source, key, state) in &link_rows {
        has_link.insert((*source, key.as_str()));
        if state == "Obsolete" {
            obsolete_link.insert((*source, key.as_str()));
        }
    }

    let mut violations = Vec::new();
    let mut push = |item: &Item, field: &FieldDefinition, kind| {
        violations.push(Violation {
            item_id: item.id,
            item_code: item.item_code.clone(),
            field_key: field.key.clone(),
            kind,
        })
    };

    for field in &fields {
        if field.is_computed() {
            continue;
        }
        let pattern = field
            .config
            .get("pattern")
            .and_then(|v| v.as_str())
            .and_then(|p| compile_pattern(p).ok());

        // Values shared by more than one record
        let mut counts: HashMap<String, usize> = HashMap::new();
        if is_unique(field) {
            for item in &items {
                if let Some(v) = item.properties.get(&field.key).filter(|v| !v.is_null()) {
                    *counts.entry(unique_key(v)).or_default() += 1;
                }
            }
        }

        for item in &items {
            if field.data_type == "record_link" {
                let key = (item.id, field.key.as_str());
                if field.is_required && !has_link.contains(&key) {
                    push(item, field, ViolationKind::MissingRequired);
                }
                if obsolete_link.contains(&key) {
                    push(item, field, ViolationKind::ObsoleteLink);
                }
                continue;
            }

            let value = item.properties.get(&field.key).filter(|v| !v.is_null());
            let Some(value) = value else {
                if field.is_required {
                    push(item, field, ViolationKind::MissingRequired);
                }
                continue;
            };
            if counts.get(&unique_key(value)).copied().unwrap_or(0) > 1 {
                push(item, field, ViolationKind::Duplicate);
            }
            if check_range(value, field).is_err() {
                push(item, field, ViolationKind::OutOfRange);
            }
            if let (Some(re), Some(s)) = (&pattern, value.as_str()) {
                if !re.is_match(s) {
                    push(item, field, ViolationKind::PatternMismatch);
                }
            }
        }
    }

    Ok(violations)
}

/// How many records break any rule on `field_key`.
pub async fn count_field_violations(
    pool: &PgPool,
    item_type_id: Uuid,
    field_key: &str,
) -> AppResult<i64> {
    let mut conn = pool.acquire().await?;
    count_field_violations_conn(&mut conn, item_type_id, field_key).await
}

/// [`count_field_violations`] on a connection.
pub async fn count_field_violations_conn(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    field_key: &str,
) -> AppResult<i64> {
    let items: HashSet<Uuid> = find_violations_conn(conn, item_type_id)
        .await?
        .into_iter()
        .filter(|v| v.field_key == field_key)
        .map(|v| v.item_id)
        .collect();
    Ok(items.len() as i64)
}

/// Comparable form of a value; numbers compare by value (5 == 5.0).
fn unique_key(v: &Value) -> String {
    match v {
        Value::Number(n) => n.as_f64().map(|f| f.to_string()).unwrap_or_default(),
        _ => v.to_string(),
    }
}
