//! Baselines: a named snapshot of a table (or a picked set of its records) at
//! the revisions they had, and a compare of that snapshot with today.

use std::collections::{HashMap, HashSet};

use axum::{
    extract::{Path, Query, State},
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::actor::Actor;
use crate::audit::insert_outbox;
use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::routes::items::hydrate::{get_fields_for_type, get_item_type_by_slug};
use crate::snapshot::{self, FieldChange, LinkRef, Snapshot};

pub const MAX_NAME_LEN: usize = 100;

#[derive(Debug, Deserialize)]
pub struct CreateBaseline {
    pub name: String,
    pub description: Option<String>,
    /// The records to include (any revision ids of this table). Omit for the
    /// whole table at its latest revisions.
    pub item_ids: Option<Vec<Uuid>>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct BaselineSummary {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub scope: String,
    pub type_slug: String,
    pub type_name: String,
    pub type_icon: String,
    pub record_count: i64,
    pub created_by: String,
    pub created_by_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct BaselineEntry {
    pub item_id: Uuid,
    pub item_code: String,
    pub revision: String,
    pub lifecycle_state: String,
    pub label: String,
    pub properties: serde_json::Value,
    /// Link field key to the targets it held: `[{ target_id, item_code, revision, label }]`
    pub links: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct BaselineDetail {
    #[serde(flatten)]
    pub summary: BaselineSummary,
    pub fields: Vec<FieldDefinition>,
    pub entries: Vec<BaselineEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecordRef {
    pub item_id: Uuid,
    pub revision: String,
    pub lifecycle_state: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompareRow {
    pub item_code: String,
    pub label: String,
    /// `changed` | `added` | `removed` | `unchanged`
    pub status: String,
    pub baseline: Option<RecordRef>,
    pub current: Option<RecordRef>,
    pub changes: Vec<FieldChange>,
}

#[derive(Debug, Default, Serialize)]
pub struct CompareCounts {
    pub changed: usize,
    pub added: usize,
    pub removed: usize,
    pub unchanged: usize,
}

#[derive(Debug, Serialize)]
pub struct BaselineCompare {
    pub baseline: BaselineSummary,
    pub counts: CompareCounts,
    pub rows: Vec<CompareRow>,
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    #[serde(rename = "type")]
    pub type_slug: Option<String>,
}

const SUMMARY_SELECT: &str = r#"SELECT b.id, b.name, b.description, b.scope,
           t.slug AS type_slug, t.name AS type_name, t.icon AS type_icon,
           (SELECT count(*) FROM baseline_items bi WHERE bi.baseline_id = b.id) AS record_count,
           b.created_by, b.created_by_id, b.created_at
    FROM baselines b JOIN item_types t ON t.id = b.item_type_id"#;

async fn load_summary(pool: &PgPool, id: Uuid) -> AppResult<BaselineSummary> {
    sqlx::query_as::<_, BaselineSummary>(&format!("{SUMMARY_SELECT} WHERE b.id = $1"))
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound("Baseline not found".to_string()))
}

/// `GET /api/baselines?type=<slug>`: newest first.
pub async fn list_baselines(
    State(pool): State<PgPool>,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<Vec<BaselineSummary>>> {
    let slug = query
        .type_slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let rows = sqlx::query_as::<_, BaselineSummary>(&format!(
        "{SUMMARY_SELECT} WHERE ($1::text IS NULL OR t.slug = $1) ORDER BY b.created_at DESC, b.id DESC"
    ))
    .bind(slug)
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

/// `POST /api/item-types/{slug}/baselines`: freeze the records as they are now.
pub async fn create_baseline(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    actor: Actor,
    Json(input): Json<CreateBaseline>,
) -> AppResult<Json<BaselineSummary>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let fields = get_fields_for_type(&pool, item_type.id).await?;

    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::field("name", "Give the baseline a name"));
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(AppError::field(
            "name",
            format!("Keep the name under {MAX_NAME_LEN} characters"),
        ));
    }
    let description = input
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(ids) = &input.item_ids {
        if ids.is_empty() {
            return Err(AppError::field(
                "item_ids",
                "Pick at least one record, or leave item_ids out for the whole table",
            ));
        }
    }

    let mut tx = pool.begin().await?;
    let now = Utc::now();

    // Lock the table row so a name check and insert can't race another create
    sqlx::query("SELECT id FROM item_types WHERE id = $1 FOR UPDATE")
        .bind(item_type.id)
        .execute(&mut *tx)
        .await?;
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM baselines WHERE item_type_id = $1 AND lower(btrim(name)) = lower($2))",
    )
    .bind(item_type.id)
    .bind(&name)
    .fetch_one(&mut *tx)
    .await?;
    if taken {
        return Err(AppError::Conflict(format!(
            "{} already has a baseline called \"{}\"",
            item_type.name, name
        )));
    }

    // FOR SHARE: nobody edits a record between its snapshot and the commit
    let (scope, items) = match &input.item_ids {
        None => (
            "table",
            sqlx::query_as::<_, Item>(&format!(
                "SELECT {} FROM items WHERE item_type_id = $1 AND is_latest ORDER BY item_code FOR SHARE",
                ITEM_COLUMNS
            ))
            .bind(item_type.id)
            .fetch_all(&mut *tx)
            .await?,
        ),
        Some(ids) => {
            let items = sqlx::query_as::<_, Item>(&format!(
                "SELECT {} FROM items WHERE id = ANY($1) ORDER BY item_code FOR SHARE",
                ITEM_COLUMNS
            ))
            .bind(ids)
            .fetch_all(&mut *tx)
            .await?;
            let found: HashSet<Uuid> = items
                .iter()
                .filter(|i| i.item_type_id == item_type.id)
                .map(|i| i.id)
                .collect();
            if let Some(missing) = ids.iter().find(|id| !found.contains(id)) {
                return Err(AppError::field(
                    "item_ids",
                    format!("{missing} is not a record in {}", item_type.name),
                ));
            }
            let mut codes = HashSet::new();
            if let Some(dup) = items.iter().find(|i| !codes.insert(&i.item_code)) {
                return Err(AppError::field(
                    "item_ids",
                    format!("{} is picked twice; pick one revision", dup.item_code),
                ));
            }
            ("selection", items)
        }
    };
    if items.is_empty() {
        return Err(AppError::field(
            "item_ids",
            format!("{} has no records to baseline yet", item_type.name),
        ));
    }

    let baseline_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO baselines (id, item_type_id, name, description, scope,
                                  created_by, created_by_id, created_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
    )
    .bind(baseline_id)
    .bind(item_type.id)
    .bind(&name)
    .bind(&description)
    .bind(scope)
    .bind(&actor.name)
    .bind(actor.id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let snapshots = snapshot::load_snapshots(&mut tx, &items).await?;
    let label_key = item_type.label_field_key.as_deref();
    for item in &items {
        let snap = &snapshots[&item.id];
        sqlx::query(
            r#"INSERT INTO baseline_items (baseline_id, item_id, item_code, revision,
                                           lifecycle_state, label, properties, links)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
        )
        .bind(baseline_id)
        .bind(item.id)
        .bind(&item.item_code)
        .bind(&item.revision)
        .bind(&item.lifecycle_state)
        .bind(snapshot::label_for(item, &fields, label_key))
        .bind(&snap.properties)
        .bind(serde_json::to_value(&snap.links).unwrap_or_default())
        .execute(&mut *tx)
        .await?;
    }

    // One BASELINE row per record, so each record's history says which
    // baselines hold which of its revisions.
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, new_value, changed_by, changed_by_id,
                                   changed_at, comment)
           SELECT uuidv, item_id, 'BASELINE', $2, $3, $4, $5, $6
           FROM unnest($1::uuid[], $7::uuid[]) AS u(item_id, uuidv)"#,
    )
    .bind(items.iter().map(|i| i.id).collect::<Vec<_>>())
    .bind(serde_json::json!({ "baseline_id": baseline_id, "name": name }))
    .bind(&actor.name)
    .bind(actor.id)
    .bind(now)
    .bind(&name)
    .bind(items.iter().map(|_| Uuid::now_v7()).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;

    insert_outbox(
        &mut tx,
        "baseline",
        baseline_id,
        "BASELINE_CREATED",
        serde_json::json!({
            "name": name,
            "item_type": item_type.slug,
            "scope": scope,
            "records": items.iter().map(|i| serde_json::json!({
                "item_id": i.id, "item_code": i.item_code, "revision": i.revision
            })).collect::<Vec<_>>(),
        }),
    )
    .await?;

    tx.commit().await?;
    Ok(Json(load_summary(&pool, baseline_id).await?))
}

async fn load_entries(pool: &PgPool, id: Uuid) -> AppResult<Vec<BaselineEntry>> {
    Ok(sqlx::query_as::<_, BaselineEntry>(
        r#"SELECT item_id, item_code, revision, lifecycle_state, label, properties, links
           FROM baseline_items WHERE baseline_id = $1 ORDER BY item_code"#,
    )
    .bind(id)
    .fetch_all(pool)
    .await?)
}

async fn baseline_type_id(pool: &PgPool, id: Uuid) -> AppResult<Uuid> {
    Ok(
        sqlx::query_scalar("SELECT item_type_id FROM baselines WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await?,
    )
}

/// `GET /api/baselines/{id}`: the frozen records, with the table's columns.
pub async fn get_baseline(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<BaselineDetail>> {
    let summary = load_summary(&pool, id).await?;
    let fields = get_fields_for_type(&pool, baseline_type_id(&pool, id).await?).await?;
    let entries = load_entries(&pool, id).await?;
    Ok(Json(BaselineDetail {
        summary,
        fields,
        entries,
    }))
}

/// `GET /api/baselines/{id}/compare`: each baselined record against its latest
/// revision now; for a whole-table baseline, also the records added since.
pub async fn compare_baseline(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<BaselineCompare>> {
    let summary = load_summary(&pool, id).await?;
    let type_id = baseline_type_id(&pool, id).await?;
    let item_type = crate::routes::items::hydrate::load_item_type(&pool, type_id).await?;
    let fields = get_fields_for_type(&pool, type_id).await?;
    let entries = load_entries(&pool, id).await?;

    let current = sqlx::query_as::<_, Item>(&format!(
        "SELECT {} FROM items WHERE item_type_id = $1 AND is_latest ORDER BY item_code",
        ITEM_COLUMNS
    ))
    .bind(type_id)
    .fetch_all(&pool)
    .await?;
    let mut conn = pool.acquire().await?;
    let snapshots = snapshot::load_snapshots(&mut conn, &current).await?;
    let current_by_code: HashMap<&str, &Item> =
        current.iter().map(|i| (i.item_code.as_str(), i)).collect();
    let label_key = item_type.label_field_key.as_deref();
    let record_ref = |i: &Item| RecordRef {
        item_id: i.id,
        revision: i.revision.clone(),
        lifecycle_state: i.lifecycle_state.clone(),
    };

    let mut counts = CompareCounts::default();
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    for entry in &entries {
        seen.insert(entry.item_code.as_str());
        let then = Snapshot {
            properties: entry.properties.clone(),
            links: serde_json::from_value::<std::collections::BTreeMap<String, Vec<LinkRef>>>(
                entry.links.clone(),
            )
            .unwrap_or_default(),
        };
        let baseline_ref = Some(RecordRef {
            item_id: entry.item_id,
            revision: entry.revision.clone(),
            lifecycle_state: entry.lifecycle_state.clone(),
        });
        match current_by_code.get(entry.item_code.as_str()) {
            None => {
                counts.removed += 1;
                rows.push(CompareRow {
                    item_code: entry.item_code.clone(),
                    label: entry.label.clone(),
                    status: "removed".into(),
                    baseline: baseline_ref,
                    current: None,
                    changes: Vec::new(),
                });
            }
            Some(now) => {
                let changes = snapshot::diff(&fields, &then, &snapshots[&now.id]);
                let changed = !changes.is_empty() || now.revision != entry.revision;
                if changed {
                    counts.changed += 1;
                } else {
                    counts.unchanged += 1;
                }
                rows.push(CompareRow {
                    item_code: entry.item_code.clone(),
                    label: snapshot::label_for(now, &fields, label_key),
                    status: if changed { "changed" } else { "unchanged" }.into(),
                    baseline: baseline_ref,
                    current: Some(record_ref(now)),
                    changes,
                });
            }
        }
    }
    if summary.scope == "table" {
        for now in current
            .iter()
            .filter(|i| !seen.contains(i.item_code.as_str()))
        {
            counts.added += 1;
            rows.push(CompareRow {
                item_code: now.item_code.clone(),
                label: snapshot::label_for(now, &fields, label_key),
                status: "added".into(),
                baseline: None,
                current: Some(record_ref(now)),
                changes: Vec::new(),
            });
        }
    }

    let rank = |s: &str| match s {
        "changed" => 0,
        "added" => 1,
        "removed" => 2,
        _ => 3,
    };
    rows.sort_by(|a, b| {
        rank(&a.status)
            .cmp(&rank(&b.status))
            .then_with(|| a.item_code.cmp(&b.item_code))
    });

    Ok(Json(BaselineCompare {
        baseline: summary,
        counts,
        rows,
    }))
}
