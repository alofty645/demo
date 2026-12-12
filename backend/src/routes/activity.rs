//! Central activity log: every audit row across all tables, filterable,
//! newest first, keyset-paginated on (changed_at, id), with CSV export.

use axum::{
    extract::{Query, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, QueryBuilder};
use uuid::Uuid;

use crate::audit::{link_target_id, record_labels};
use crate::error::{AppError, AppResult};
use crate::models::{ActivityEntry, ActivityPage, ActivityQuery};

pub const PAGE_SIZE: i64 = 50;

pub async fn list_activity(
    State(pool): State<PgPool>,
    Query(query): Query<ActivityQuery>,
) -> AppResult<Response> {
    let csv = query.format.as_deref() == Some("csv");
    let cursor = match (&query.cursor, csv) {
        (Some(c), false) if !c.is_empty() => Some(decode_cursor(c)?),
        _ => None,
    };

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"SELECT a.id, a.changed_at, a.changed_by AS user_name, a.changed_by_id AS user_id,
                  a.action, a.item_id, i.item_code, i.revision,
                  t.slug AS type_slug, t.name AS type_name,
                  a.field_key, a.old_value, a.new_value, a.comment
           FROM audit_logs a
           JOIN items i ON i.id = a.item_id
           JOIN item_types t ON t.id = i.item_type_id
           WHERE true"#,
    );

    if let Some(slug) = non_empty(&query.type_slug) {
        qb.push(" AND t.slug = ").push_bind(slug.to_string());
    }
    if let Some(code) = non_empty(&query.item_code) {
        qb.push(" AND lower(i.item_code) = lower(")
            .push_bind(code.to_string())
            .push(")");
    }
    if let Some(user_id) = query.user_id {
        qb.push(" AND a.changed_by_id = ").push_bind(user_id);
    }
    if let Some(actions) = non_empty(&query.action) {
        let list: Vec<String> = actions
            .split(',')
            .map(|a| a.trim().to_uppercase())
            .filter(|a| !a.is_empty())
            .collect();
        qb.push(" AND a.action = ANY(").push_bind(list).push(")");
    }
    if let Some(batch) = query.batch {
        qb.push(" AND a.import_batch_id = ").push_bind(batch);
    }
    if let Some(from) = query.from {
        qb.push(" AND a.changed_at >= ").push_bind(from);
    }
    if let Some(to) = query.to {
        qb.push(" AND a.changed_at < ").push_bind(to);
    }
    if let Some(q) = non_empty(&query.q) {
        let pattern = format!("%{}%", escape_like(q));
        qb.push(" AND (i.item_code ILIKE ")
            .push_bind(pattern.clone())
            .push(" OR a.changed_by ILIKE ")
            .push_bind(pattern.clone())
            .push(" OR a.field_key ILIKE ")
            .push_bind(pattern.clone())
            .push(" OR a.old_value::text ILIKE ")
            .push_bind(pattern.clone())
            .push(" OR a.new_value::text ILIKE ")
            .push_bind(pattern.clone())
            .push(" OR a.comment ILIKE ")
            .push_bind(pattern)
            .push(")");
    }
    if let Some((at, id)) = cursor {
        qb.push(" AND (a.changed_at, a.id) < (")
            .push_bind(at)
            .push(", ")
            .push_bind(id)
            .push(")");
    }
    qb.push(" ORDER BY a.changed_at DESC, a.id DESC");
    if !csv {
        qb.push(" LIMIT ").push_bind(PAGE_SIZE + 1);
    }

    let mut entries: Vec<ActivityEntry> = qb.build_query_as().fetch_all(&pool).await?;
    label_link_targets(&pool, &mut entries).await?;

    if csv {
        return Ok(csv_response(&entries));
    }

    let next_cursor = if entries.len() as i64 > PAGE_SIZE {
        entries.truncate(PAGE_SIZE as usize);
        entries.last().map(|e| encode_cursor(e.changed_at, e.id))
    } else {
        None
    };
    Ok(Json(ActivityPage {
        entries,
        next_cursor,
    })
    .into_response())
}

/// Fill `link_target` on link rows with the linked record's code and revision.
async fn label_link_targets(pool: &PgPool, entries: &mut [ActivityEntry]) -> AppResult<()> {
    let ids: Vec<Uuid> = entries
        .iter()
        .filter_map(|e| link_target_id(&e.action, &e.old_value, &e.new_value))
        .collect();
    let labels = record_labels(pool, &ids).await?;
    for e in entries.iter_mut() {
        e.link_target = link_target_id(&e.action, &e.old_value, &e.new_value)
            .and_then(|id| labels.get(&id).cloned());
    }
    Ok(())
}

fn non_empty(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Cursor = base64 of `changed_at|id`, with changed_at at microsecond precision.
pub fn encode_cursor(at: DateTime<Utc>, id: Uuid) -> String {
    URL_SAFE_NO_PAD.encode(format!(
        "{}|{}",
        at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
        id
    ))
}

fn decode_cursor(cursor: &str) -> AppResult<(DateTime<Utc>, Uuid)> {
    let bad = || AppError::BadRequest("Invalid activity cursor".to_string());
    let raw = URL_SAFE_NO_PAD.decode(cursor.trim()).map_err(|_| bad())?;
    let raw = String::from_utf8(raw).map_err(|_| bad())?;
    let (at, id) = raw.split_once('|').ok_or_else(bad)?;
    let at = DateTime::parse_from_rfc3339(at)
        .map_err(|_| bad())?
        .with_timezone(&Utc);
    let id = Uuid::parse_str(id).map_err(|_| bad())?;
    Ok((at, id))
}

fn csv_response(entries: &[ActivityEntry]) -> Response {
    let mut out = String::from("time,user,action,table,record,revision,field,old,new,comment\n");
    for e in entries {
        let row = [
            e.changed_at
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            e.user_name.clone(),
            e.action.clone(),
            e.type_name.clone(),
            e.item_code.clone(),
            e.revision.clone(),
            e.field_key.clone().unwrap_or_default(),
            csv_value(e, &e.old_value, "REMOVE_LINK"),
            csv_value(e, &e.new_value, "ADD_LINK"),
            e.comment.clone().unwrap_or_default(),
        ];
        let line: Vec<String> = row.iter().map(|f| csv_field(f)).collect();
        out.push_str(&line.join(","));
        out.push('\n');
    }
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"activity.csv\"",
            ),
        ],
        out,
    )
        .into_response()
}

/// A CSV old/new cell: the linked record's code for the side of a link row
/// that holds its id, else the stored value as text.
fn csv_value(e: &ActivityEntry, value: &Option<serde_json::Value>, link_action: &str) -> String {
    match &e.link_target {
        Some(label) if e.action == link_action => label.clone(),
        _ => value_text(value),
    }
}

/// Plain text for a JSONB value: strings unquoted, null empty, others as JSON.
pub fn value_text(v: &Option<serde_json::Value>) -> String {
    match v {
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// Quote a CSV field when needed, and defuse spreadsheet formula injection.
fn csv_field(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@']) && s.parse::<f64>().is_err() {
        format!("'{}", s)
    } else {
        s.to_string()
    };
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}
