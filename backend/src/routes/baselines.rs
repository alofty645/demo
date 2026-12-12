//! Baselines: a named snapshot of one or more tables (or a picked set of one
//! table's records) at the revisions they had, and a compare of that snapshot
//! with today.
//!
//! Scopes: `table` (every record of one table), `selection` (picked records of
//! one table) and `tables` (every record of several tables, e.g. a product).

use std::collections::{BTreeMap, HashMap, HashSet};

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
use crate::routes::items::hydrate::{get_fields_for_type, get_item_type_by_slug, load_item_type};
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

#[derive(Debug, Deserialize)]
pub struct CreateMultiBaseline {
    pub name: String,
    pub description: Option<String>,
    /// Slugs of the tables to freeze, each whole, at latest revisions.
    pub tables: Vec<String>,
}

/// One table in a baseline.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct BaselineTable {
    pub slug: String,
    pub name: String,
    pub icon: String,
    pub record_count: i64,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct BaselineSummary {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub scope: String,
    /// The one table, for `table` and `selection` baselines; null for `tables`.
    pub type_slug: Option<String>,
    pub type_name: Option<String>,
    pub type_icon: Option<String>,
    pub record_count: i64,
    pub created_by: String,
    pub created_by_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    #[sqlx(skip)]
    pub tables: Vec<BaselineTable>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct BaselineEntry {
    pub item_id: Uuid,
    pub type_slug: String,
    pub item_code: String,
    pub revision: String,
    pub lifecycle_state: String,
    pub label: String,
    pub properties: serde_json::Value,
    /// Link field key to the targets it held: `[{ target_id, item_code, revision, label }]`
    pub links: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct BaselineTableFields {
    pub slug: String,
    pub fields: Vec<FieldDefinition>,
}

#[derive(Debug, Serialize)]
pub struct BaselineDetail {
    #[serde(flatten)]
    pub summary: BaselineSummary,
    /// Each table's columns today, in the order of `summary.tables`.
    pub columns: Vec<BaselineTableFields>,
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
    pub type_slug: String,
    pub type_name: String,
    pub item_code: String,
    pub label: String,
    /// `changed` | `added` | `removed` | `unchanged`
    pub status: String,
    pub baseline: Option<RecordRef>,
    pub current: Option<RecordRef>,
    pub changes: Vec<FieldChange>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct CompareCounts {
    pub changed: usize,
    pub added: usize,
    pub removed: usize,
    pub unchanged: usize,
}

impl CompareCounts {
    fn add(&mut self, status: &str) {
        match status {
            "changed" => self.changed += 1,
            "added" => self.added += 1,
            "removed" => self.removed += 1,
            _ => self.unchanged += 1,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TableCounts {
    pub slug: String,
    pub name: String,
    pub icon: String,
    pub counts: CompareCounts,
}

#[derive(Debug, Serialize)]
pub struct BaselineCompare {
    pub baseline: BaselineSummary,
    /// Across every table
    pub counts: CompareCounts,
    pub tables: Vec<TableCounts>,
    /// Grouped by table (in `tables` order), then changed, added, removed, unchanged
    pub rows: Vec<CompareRow>,
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    /// Baselines that include this table
    #[serde(rename = "type")]
    pub type_slug: Option<String>,
}

const SUMMARY_SELECT: &str = r#"SELECT b.id, b.name, b.description, b.scope,
           t.slug AS type_slug, t.name AS type_name, t.icon AS type_icon,
           (SELECT count(*) FROM baseline_items bi WHERE bi.baseline_id = b.id) AS record_count,
           b.created_by, b.created_by_id, b.created_at
    FROM baselines b LEFT JOIN item_types t ON t.id = b.item_type_id"#;

/// Fill `tables` on each summary in one query.
async fn attach_tables(pool: &PgPool, summaries: &mut [BaselineSummary]) -> AppResult<()> {
    let ids: Vec<Uuid> = summaries.iter().map(|s| s.id).collect();
    let rows: Vec<(Uuid, String, String, String, i64)> = sqlx::query_as(
        r#"SELECT bt.baseline_id, t.slug, t.name, t.icon,
                  (SELECT count(*) FROM baseline_items bi
                   WHERE bi.baseline_id = bt.baseline_id AND bi.item_type_id = t.id)
           FROM baseline_tables bt JOIN item_types t ON t.id = bt.item_type_id
           WHERE bt.baseline_id = ANY($1)
           ORDER BY t.name"#,
    )
    .bind(&ids)
    .fetch_all(pool)
    .await?;
    let mut by_id: HashMap<Uuid, Vec<BaselineTable>> = HashMap::new();
    for (id, slug, name, icon, record_count) in rows {
        by_id.entry(id).or_default().push(BaselineTable {
            slug,
            name,
            icon,
            record_count,
        });
    }
    for s in summaries.iter_mut() {
        s.tables = by_id.remove(&s.id).unwrap_or_default();
    }
    Ok(())
}

async fn load_summary(pool: &PgPool, id: Uuid) -> AppResult<BaselineSummary> {
    let summary =
        sqlx::query_as::<_, BaselineSummary>(&format!("{SUMMARY_SELECT} WHERE b.id = $1"))
            .bind(id)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| AppError::NotFound("Baseline not found".to_string()))?;
    let mut one = [summary];
    attach_tables(pool, &mut one).await?;
    let [summary] = one;
    Ok(summary)
}

/// `GET /api/baselines?type=<slug>`: newest first; with `type`, those that include that table.
pub async fn list_baselines(
    State(pool): State<PgPool>,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<Vec<BaselineSummary>>> {
    let slug = query
        .type_slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut rows = sqlx::query_as::<_, BaselineSummary>(&format!(
        r#"{SUMMARY_SELECT}
           WHERE $1::text IS NULL OR EXISTS (
               SELECT 1 FROM baseline_tables bt JOIN item_types tt ON tt.id = bt.item_type_id
               WHERE bt.baseline_id = b.id AND tt.slug = $1)
           ORDER BY b.created_at DESC, b.id DESC"#
    ))
    .bind(slug)
    .fetch_all(&pool)
    .await?;
    attach_tables(&pool, &mut rows).await?;
    Ok(Json(rows))
}

fn clean_name(name: &str) -> AppResult<String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::field("name", "Give the baseline a name"));
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(AppError::field(
            "name",
            format!("Keep the name under {MAX_NAME_LEN} characters"),
        ));
    }
    Ok(name)
}

fn clean_description(description: &Option<String>) -> Option<String> {
    description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `POST /api/item-types/{slug}/baselines`: freeze one table (or picked records) as it is now.
pub async fn create_baseline(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    actor: Actor,
    Json(input): Json<CreateBaseline>,
) -> AppResult<Json<BaselineSummary>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let name = clean_name(&input.name)?;
    if let Some(ids) = &input.item_ids {
        if ids.is_empty() {
            return Err(AppError::field(
                "item_ids",
                "Pick at least one record, or leave item_ids out for the whole table",
            ));
        }
    }
    let scope = if input.item_ids.is_some() {
        "selection"
    } else {
        "table"
    };
    let id = save(
        &pool,
        &actor,
        &name,
        clean_description(&input.description),
        scope,
        vec![item_type],
        input.item_ids.as_deref(),
    )
    .await?;
    Ok(Json(load_summary(&pool, id).await?))
}

/// `POST /api/baselines`: freeze several whole tables (e.g. a product) as they are now.
pub async fn create_multi_baseline(
    State(pool): State<PgPool>,
    actor: Actor,
    Json(input): Json<CreateMultiBaseline>,
) -> AppResult<Json<BaselineSummary>> {
    let name = clean_name(&input.name)?;
    let mut slugs: Vec<&str> = input.tables.iter().map(|s| s.trim()).collect();
    slugs.sort();
    slugs.dedup();
    if slugs.is_empty() {
        return Err(AppError::field("tables", "Pick at least one table"));
    }
    let mut types = Vec::with_capacity(slugs.len());
    for slug in slugs {
        types.push(
            get_item_type_by_slug(&pool, slug)
                .await
                .map_err(|_| AppError::field("tables", format!("No table called '{slug}'")))?,
        );
    }
    // One table is an ordinary table baseline
    let scope = if types.len() == 1 { "table" } else { "tables" };
    let id = save(
        &pool,
        &actor,
        &name,
        clean_description(&input.description),
        scope,
        types,
        None,
    )
    .await?;
    Ok(Json(load_summary(&pool, id).await?))
}

/// Snapshot the records and write the baseline, its audit rows and outbox
/// event in one transaction.
async fn save(
    pool: &PgPool,
    actor: &Actor,
    name: &str,
    description: Option<String>,
    scope: &str,
    types: Vec<ItemType>,
    item_ids: Option<&[Uuid]>,
) -> AppResult<Uuid> {
    let mut fields_by_type = HashMap::new();
    for t in &types {
        fields_by_type.insert(t.id, get_fields_for_type(pool, t.id).await?);
    }
    let type_ids: Vec<Uuid> = types.iter().map(|t| t.id).collect();
    let owner = (types.len() == 1).then(|| types[0].id);

    let mut tx = pool.begin().await?;
    let now = Utc::now();

    // Serialise baseline saves so a name check and insert can't race
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('baselines'))")
        .execute(&mut *tx)
        .await?;
    let taken: bool = sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM baselines
           WHERE item_type_id IS NOT DISTINCT FROM $1 AND lower(btrim(name)) = lower($2))"#,
    )
    .bind(owner)
    .bind(name)
    .fetch_one(&mut *tx)
    .await?;
    if taken {
        let whose = match owner {
            Some(_) => types[0].name.clone(),
            None => "A multi-table baseline".to_string(),
        };
        let msg = match owner {
            Some(_) => format!("{whose} already has a baseline called \"{name}\""),
            None => format!("{whose} is already called \"{name}\""),
        };
        return Err(AppError::Conflict(msg));
    }

    // FOR SHARE: nobody edits a record between its snapshot and the commit
    let items = match item_ids {
        None => {
            sqlx::query_as::<_, Item>(&format!(
                "SELECT {} FROM items WHERE item_type_id = ANY($1) AND is_latest ORDER BY item_code FOR SHARE",
                ITEM_COLUMNS
            ))
            .bind(&type_ids)
            .fetch_all(&mut *tx)
            .await?
        }
        Some(ids) => {
            let table = &types[0];
            let items = sqlx::query_as::<_, Item>(&format!(
                "SELECT {} FROM items WHERE id = ANY($1) ORDER BY item_code FOR SHARE",
                ITEM_COLUMNS
            ))
            .bind(ids)
            .fetch_all(&mut *tx)
            .await?;
            let found: HashSet<Uuid> = items
                .iter()
                .filter(|i| i.item_type_id == table.id)
                .map(|i| i.id)
                .collect();
            if let Some(missing) = ids.iter().find(|id| !found.contains(id)) {
                return Err(AppError::field(
                    "item_ids",
                    format!("{missing} is not a record in {}", table.name),
                ));
            }
            let mut codes = HashSet::new();
            if let Some(dup) = items.iter().find(|i| !codes.insert(&i.item_code)) {
                return Err(AppError::field(
                    "item_ids",
                    format!("{} is picked twice; pick one revision", dup.item_code),
                ));
            }
            items
        }
    };
    if items.is_empty() {
        let what = if types.len() == 1 {
            types[0].name.clone()
        } else {
            "These tables".to_string()
        };
        let key = if owner.is_some() {
            "item_ids"
        } else {
            "tables"
        };
        return Err(AppError::field(
            key,
            format!("{what} has no records to baseline yet"),
        ));
    }

    let baseline_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO baselines (id, item_type_id, name, description, scope,
                                  created_by, created_by_id, created_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
    )
    .bind(baseline_id)
    .bind(owner)
    .bind(name)
    .bind(&description)
    .bind(scope)
    .bind(&actor.name)
    .bind(actor.id)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO baseline_tables (baseline_id, item_type_id) SELECT $1, unnest($2::uuid[])",
    )
    .bind(baseline_id)
    .bind(&type_ids)
    .execute(&mut *tx)
    .await?;

    let label_keys: HashMap<Uuid, Option<&str>> = types
        .iter()
        .map(|t| (t.id, t.label_field_key.as_deref()))
        .collect();
    let snapshots = snapshot::load_snapshots(&mut tx, &items).await?;
    for item in &items {
        let snap = &snapshots[&item.id];
        let fields = &fields_by_type[&item.item_type_id];
        sqlx::query(
            r#"INSERT INTO baseline_items (baseline_id, item_id, item_type_id, item_code, revision,
                                           lifecycle_state, label, properties, links)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)"#,
        )
        .bind(baseline_id)
        .bind(item.id)
        .bind(item.item_type_id)
        .bind(&item.item_code)
        .bind(&item.revision)
        .bind(&item.lifecycle_state)
        .bind(snapshot::label_for(
            item,
            fields,
            label_keys[&item.item_type_id],
        ))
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
    .bind(name)
    .bind(items.iter().map(|_| Uuid::now_v7()).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;

    let slug_of: HashMap<Uuid, &str> = types.iter().map(|t| (t.id, t.slug.as_str())).collect();
    insert_outbox(
        &mut tx,
        "baseline",
        baseline_id,
        "BASELINE_CREATED",
        serde_json::json!({
            "name": name,
            "scope": scope,
            "item_types": types.iter().map(|t| &t.slug).collect::<Vec<_>>(),
            "records": items.iter().map(|i| serde_json::json!({
                "item_id": i.id, "item_type": slug_of[&i.item_type_id],
                "item_code": i.item_code, "revision": i.revision
            })).collect::<Vec<_>>(),
        }),
    )
    .await?;

    tx.commit().await?;
    Ok(baseline_id)
}

async fn load_entries(pool: &PgPool, id: Uuid) -> AppResult<Vec<BaselineEntry>> {
    Ok(sqlx::query_as::<_, BaselineEntry>(
        r#"SELECT bi.item_id, t.slug AS type_slug, bi.item_code, bi.revision, bi.lifecycle_state,
                  bi.label, bi.properties, bi.links
           FROM baseline_items bi JOIN item_types t ON t.id = bi.item_type_id
           WHERE bi.baseline_id = $1 ORDER BY t.name, bi.item_code"#,
    )
    .bind(id)
    .fetch_all(pool)
    .await?)
}

/// The baseline's tables, ordered by name.
async fn baseline_types(pool: &PgPool, id: Uuid) -> AppResult<Vec<ItemType>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        r#"SELECT bt.item_type_id FROM baseline_tables bt JOIN item_types t ON t.id = bt.item_type_id
           WHERE bt.baseline_id = $1 ORDER BY t.name"#,
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::with_capacity(ids.len());
    for type_id in ids {
        out.push(load_item_type(pool, type_id).await?);
    }
    Ok(out)
}

/// `GET /api/baselines/{id}`: the frozen records, with each table's columns.
pub async fn get_baseline(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<BaselineDetail>> {
    let summary = load_summary(&pool, id).await?;
    let mut columns = Vec::new();
    for t in baseline_types(&pool, id).await? {
        columns.push(BaselineTableFields {
            fields: get_fields_for_type(&pool, t.id).await?,
            slug: t.slug,
        });
    }
    let entries = load_entries(&pool, id).await?;
    Ok(Json(BaselineDetail {
        summary,
        columns,
        entries,
    }))
}

/// `GET /api/baselines/{id}/compare`: each baselined record against its latest
/// revision now; for whole-table baselines, also the records added since.
pub async fn compare_baseline(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<BaselineCompare>> {
    let summary = load_summary(&pool, id).await?;
    let types = baseline_types(&pool, id).await?;
    let entries = load_entries(&pool, id).await?;
    let report_added = summary.scope != "selection";

    let mut entries_by_slug: BTreeMap<&str, Vec<&BaselineEntry>> = BTreeMap::new();
    for e in &entries {
        entries_by_slug
            .entry(e.type_slug.as_str())
            .or_default()
            .push(e);
    }

    let mut conn = pool.acquire().await?;
    let mut counts = CompareCounts::default();
    let mut tables = Vec::with_capacity(types.len());
    let mut rows = Vec::new();
    for item_type in &types {
        let fields = get_fields_for_type(&pool, item_type.id).await?;
        let current = sqlx::query_as::<_, Item>(&format!(
            "SELECT {} FROM items WHERE item_type_id = $1 AND is_latest ORDER BY item_code",
            ITEM_COLUMNS
        ))
        .bind(item_type.id)
        .fetch_all(&pool)
        .await?;
        let snapshots = snapshot::load_snapshots(&mut conn, &current).await?;
        let current_by_code: HashMap<&str, &Item> =
            current.iter().map(|i| (i.item_code.as_str(), i)).collect();
        let label_key = item_type.label_field_key.as_deref();
        let record_ref = |i: &Item| RecordRef {
            item_id: i.id,
            revision: i.revision.clone(),
            lifecycle_state: i.lifecycle_state.clone(),
        };
        let row = |item_code: &str, label: String, status: &str| CompareRow {
            type_slug: item_type.slug.clone(),
            type_name: item_type.name.clone(),
            item_code: item_code.to_string(),
            label,
            status: status.to_string(),
            baseline: None,
            current: None,
            changes: Vec::new(),
        };

        let mut table_rows = Vec::new();
        let mut seen = HashSet::new();
        for entry in entries_by_slug
            .get(item_type.slug.as_str())
            .into_iter()
            .flatten()
        {
            seen.insert(entry.item_code.as_str());
            let then = Snapshot {
                properties: entry.properties.clone(),
                links: serde_json::from_value::<BTreeMap<String, Vec<LinkRef>>>(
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
                None => table_rows.push(CompareRow {
                    baseline: baseline_ref,
                    ..row(&entry.item_code, entry.label.clone(), "removed")
                }),
                Some(now) => {
                    let changes = snapshot::diff(&fields, &then, &snapshots[&now.id]);
                    let changed = !changes.is_empty() || now.revision != entry.revision;
                    table_rows.push(CompareRow {
                        baseline: baseline_ref,
                        current: Some(record_ref(now)),
                        changes,
                        ..row(
                            &entry.item_code,
                            snapshot::label_for(now, &fields, label_key),
                            if changed { "changed" } else { "unchanged" },
                        )
                    });
                }
            }
        }
        if report_added {
            for now in current
                .iter()
                .filter(|i| !seen.contains(i.item_code.as_str()))
            {
                table_rows.push(CompareRow {
                    current: Some(record_ref(now)),
                    ..row(
                        &now.item_code,
                        snapshot::label_for(now, &fields, label_key),
                        "added",
                    )
                });
            }
        }

        let rank = |s: &str| match s {
            "changed" => 0,
            "added" => 1,
            "removed" => 2,
            _ => 3,
        };
        table_rows.sort_by(|a, b| {
            rank(&a.status)
                .cmp(&rank(&b.status))
                .then_with(|| a.item_code.cmp(&b.item_code))
        });
        let mut table_counts = CompareCounts::default();
        for r in &table_rows {
            table_counts.add(&r.status);
            counts.add(&r.status);
        }
        tables.push(TableCounts {
            slug: item_type.slug.clone(),
            name: item_type.name.clone(),
            icon: item_type.icon.clone(),
            counts: table_counts,
        });
        rows.extend(table_rows);
    }

    Ok(Json(BaselineCompare {
        baseline: summary,
        counts,
        tables,
        rows,
    }))
}
