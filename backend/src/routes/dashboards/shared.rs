//! Shared dashboards: a named page of charts drawn from any tables, for a
//! product or programme view that no single table's Dashboard tab gives.
//!
//! Each chart keeps its own table (`dashboard_charts.item_type_id`) and is
//! worked out exactly like a chart on that table's tab ([`super::chart_data`],
//! [`super::line_data`]), so every chart kind, link path, calculated column
//! and chart filter behaves the same. Records are loaded once per table per
//! request. Anyone can create and edit shared dashboards (no sign-in in the POC).

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State},
    Extension, Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::engine::{self, check_filters, describe, parse_filters, Columns, Filter, Schema};
use super::{
    chart_data, history_chart, line_data, notes, problem, resolve_tz, validate_any, ChartInput,
    DashboardChart, ReorderInput, ValuesQuery, CHART_COLUMNS, MAX_CHARTS,
};
use crate::actor::Actor;
use crate::audit::insert_outbox;
use crate::design::{
    self, ChartScope, DesignPolicy, DraftInfo, DraftParam, DraftQuery, OpenDraftInfo, Target,
};
use crate::error::{AppError, AppResult};
use crate::owners::OwnerRef;
use crate::routes::items::hydrate::get_item_type_by_slug;

const MAX_NAME: usize = 120;

/// A shared dashboard's chart rows, live or one draft's (`$1` dashboard id, `$2` draft id or NULL).
const SHARED_CHARTS: &str = "dashboard_id = $1 AND draft_id IS NOT DISTINCT FROM $2";
const MAX_DESCRIPTION: usize = 500;

#[derive(Debug, Serialize)]
pub struct TableRef {
    pub slug: String,
    pub name: String,
    pub icon: String,
}

#[derive(Debug, Serialize)]
pub struct DashboardInfo {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    /// Who looks after it (decides nothing by itself; the flow decides changes)
    pub owner: Option<Value>,
    pub chart_count: i64,
    pub tables: Vec<TableRef>,
    pub created_by: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct SharedChart {
    #[serde(flatten)]
    pub chart: DashboardChart,
    pub type_slug: String,
    pub type_name: String,
    pub type_icon: String,
    /// The dashboard filters this chart's table applies
    pub filters: Vec<Filter>,
    /// Columns of dashboard filters this chart's table doesn't have
    pub skipped_filters: Vec<String>,
    pub data: Value,
}

#[derive(Serialize)]
pub struct SharedDashboard {
    #[serde(flatten)]
    pub info: DashboardInfo,
    /// The dashboard filters asked for
    pub filters: Vec<Filter>,
    pub charts: Vec<SharedChart>,
    /// With `?draft=`: the draft being shown
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<DraftInfo>,
    /// Someone's open draft of this dashboard (live view only)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_draft: Option<OpenDraftInfo>,
}

#[derive(Debug, Deserialize)]
pub struct DashboardInput {
    pub name: Option<String>,
    /// `null` clears it; absent leaves it alone on PATCH
    #[serde(default, deserialize_with = "some_value")]
    pub description: Option<Option<String>>,
}

fn some_value<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Ok(Some(Option::deserialize(d)?))
}

#[derive(Debug, Deserialize)]
pub struct SharedChartInput {
    /// The table the chart counts (its slug); fixed once the chart exists
    pub table: Option<String>,
    #[serde(flatten)]
    pub chart: ChartInput,
}

#[derive(Debug, Deserialize)]
pub struct SharedQuery {
    pub tz: Option<String>,
    /// Dashboard filters, a JSON list of [`engine::Filter`]; each applies to
    /// the charts whose table has its column
    pub filters: Option<String>,
    /// Show this design draft instead of live
    pub draft: Option<Uuid>,
}

fn clean_name(name: Option<&str>) -> AppResult<String> {
    let name = name.map(str::trim).unwrap_or_default();
    if name.is_empty() {
        return Err(AppError::field("name", "Give the dashboard a name"));
    }
    if name.chars().count() > MAX_NAME {
        return Err(AppError::field(
            "name",
            format!("Keep the name to {} characters", MAX_NAME),
        ));
    }
    Ok(name.to_string())
}

fn clean_description(description: Option<&str>) -> AppResult<Option<String>> {
    let d = description.map(str::trim).filter(|d| !d.is_empty());
    if d.is_some_and(|d| d.chars().count() > MAX_DESCRIPTION) {
        return Err(AppError::field(
            "description",
            format!("Keep the description to {} characters", MAX_DESCRIPTION),
        ));
    }
    Ok(d.map(String::from))
}

async fn name_taken(conn: &mut PgConnection, name: &str, except: Option<Uuid>) -> AppResult<()> {
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM dashboards WHERE lower(name) = lower($1) AND id IS DISTINCT FROM $2)",
    )
    .bind(name)
    .bind(except)
    .fetch_one(conn)
    .await?;
    if taken {
        return Err(AppError::Conflict(format!(
            "There is already a dashboard called \"{}\"",
            name
        )));
    }
    Ok(())
}

/// Summaries of the dashboards `ids` names, or every dashboard; by name.
async fn infos(pool: &PgPool, id: Option<Uuid>) -> AppResult<Vec<DashboardInfo>> {
    #[allow(clippy::type_complexity)]
    let rows: Vec<(
        Uuid,
        String,
        Option<String>,
        Option<String>,
        DateTime<Utc>,
        DateTime<Utc>,
        i64,
        Option<Uuid>,
        Option<Uuid>,
        Option<String>,
    )> = sqlx::query_as(
        r#"SELECT d.id, d.name, d.description, u.name, d.created_at, d.updated_at,
                  (SELECT count(*) FROM dashboard_charts c WHERE c.dashboard_id = d.id AND c.draft_id IS NULL),
                  d.owner_user_id, d.owner_group_id, COALESCE(ou.name, og.name)
           FROM dashboards d LEFT JOIN users u ON u.id = d.created_by_id
                LEFT JOIN users ou ON ou.id = d.owner_user_id
                LEFT JOIN groups og ON og.id = d.owner_group_id
           WHERE $1::uuid IS NULL OR d.id = $1
           ORDER BY lower(d.name)"#,
    )
    .bind(id)
    .fetch_all(pool)
    .await?;

    // Tables each dashboard draws from, in the order their first chart appears
    let tables: Vec<(Uuid, String, String, String)> = sqlx::query_as(
        r#"SELECT c.dashboard_id, t.slug, t.name, t.icon
           FROM dashboard_charts c JOIN item_types t ON t.id = c.item_type_id
           WHERE c.dashboard_id IS NOT NULL AND c.draft_id IS NULL
             AND ($1::uuid IS NULL OR c.dashboard_id = $1)
           GROUP BY c.dashboard_id, t.slug, t.name, t.icon
           ORDER BY c.dashboard_id, min(c.position)"#,
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let mut by_dashboard: HashMap<Uuid, Vec<TableRef>> = HashMap::new();
    for (dashboard, slug, name, icon) in tables {
        by_dashboard
            .entry(dashboard)
            .or_default()
            .push(TableRef { slug, name, icon });
    }

    Ok(rows
        .into_iter()
        .map(
            |(
                id,
                name,
                description,
                created_by,
                created_at,
                updated_at,
                chart_count,
                owner_user,
                owner_group,
                owner_name,
            )| {
                let owner = OwnerRef::from_columns(owner_user, owner_group)
                    .map(|o| json!({ "kind": o.kind, "id": o.id, "name": owner_name }));
                DashboardInfo {
                    id,
                    name,
                    description,
                    owner,
                    chart_count,
                    tables: by_dashboard.remove(&id).unwrap_or_default(),
                    created_by,
                    created_at,
                    updated_at,
                }
            },
        )
        .collect())
}

async fn info(pool: &PgPool, id: Uuid) -> AppResult<DashboardInfo> {
    infos(pool, Some(id))
        .await?
        .pop()
        .ok_or_else(|| AppError::NotFound("Dashboard not found".into()))
}

/// Lock the dashboard row (so chart positions and names don't race); 404 if gone.
async fn lock(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    let found: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM dashboards WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(conn)
            .await?;
    found
        .map(|_| ())
        .ok_or_else(|| AppError::NotFound("Dashboard not found".into()))
}

async fn touch(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    sqlx::query("UPDATE dashboards SET updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------- Dashboards

/// `GET /api/dashboards`
pub async fn list_dashboards(State(pool): State<PgPool>) -> AppResult<Json<Vec<DashboardInfo>>> {
    Ok(Json(infos(&pool, None).await?))
}

/// `POST /api/dashboards` `{ name, description? }`
pub async fn create_dashboard(
    State(pool): State<PgPool>,
    actor: Actor,
    Json(input): Json<DashboardInput>,
) -> AppResult<Json<DashboardInfo>> {
    let name = clean_name(input.name.as_deref())?;
    let description = clean_description(input.description.flatten().as_deref())?;
    let id = Uuid::now_v7();

    let mut tx = pool.begin().await?;
    // One add at a time, so two people can't both take a name
    sqlx::query("LOCK TABLE dashboards IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    name_taken(&mut tx, &name, None).await?;
    sqlx::query(
        "INSERT INTO dashboards (id, name, description, created_by_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(id)
    .bind(&name)
    .bind(&description)
    .bind(actor.id)
    .execute(&mut *tx)
    .await?;
    insert_outbox(
        &mut tx,
        "dashboard",
        id,
        "DASHBOARD_CREATED",
        json!({ "name": name, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(info(&pool, id).await?))
}

/// `GET /api/dashboards/{id}?tz=&filters=` → the dashboard with every chart's numbers.
pub async fn get_shared_dashboard(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Query(query): Query<SharedQuery>,
) -> AppResult<Json<SharedDashboard>> {
    let tz = resolve_tz(&pool, query.tz.as_deref()).await?;
    let filters = query_filters(query.filters.as_deref())?;
    let target = Target::Dashboard(id);
    let mut conn = pool.acquire().await?;
    info(&pool, id).await?;
    let (scope, draft) =
        design::read_scope(&mut conn, &DraftQuery { draft: query.draft }, target).await?;
    let mut out = build_scoped(&pool, id, &tz, &filters, scope).await?;
    match &draft {
        Some(d) => {
            // The draft's own name, description and owner
            if let Some(name) = d.content["name"].as_str() {
                out.info.name = name.to_string();
            }
            if let Some(description) = d.content.get("description") {
                out.info.description = description.as_str().map(String::from);
            }
            if let Some(owner) = d.content.get("owner") {
                out.info.owner = match serde_json::from_value::<Option<OwnerRef>>(owner.clone())
                    .unwrap_or(None)
                {
                    Some(o) => {
                        let name = crate::owners::owner_name(&mut conn, o).await?;
                        Some(json!({ "kind": o.kind, "id": o.id, "name": name }))
                    }
                    None => None,
                };
            }
            out.draft = Some(design::draft_info(&mut conn, d).await?);
        }
        None => out.open_draft = design::open_draft_info(&mut conn, target).await?,
    }
    Ok(Json(out))
}

/// Dashboard filters from the query string (not yet checked against tables).
pub(crate) fn query_filters(raw: Option<&str>) -> AppResult<Vec<Filter>> {
    let Some(raw) = raw.filter(|r| !r.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    let value: Value = serde_json::from_str(raw)
        .map_err(|_| AppError::field("filters", "Filters must be a JSON list"))?;
    parse_filters(&value).map_err(|m| AppError::field("filters", m))
}

/// The dashboard filters one table applies, and the columns it skips.
pub(crate) type TableFilters = (Vec<Filter>, Vec<String>);

/// Which of the dashboard filters a table can apply: a filter applies where
/// the table has a column with that key (its own, or a link path), and is
/// skipped elsewhere. A filter no chart's table can apply is refused.
pub(crate) fn split_filters(
    schemas: &[(&str, &Schema)],
    filters: &[Filter],
) -> AppResult<HashMap<String, TableFilters>> {
    let mut out: HashMap<String, TableFilters> = schemas
        .iter()
        .map(|(slug, _)| (slug.to_string(), (Vec::new(), Vec::new())))
        .collect();
    for f in filters {
        let mut used = false;
        let mut first_error = None;
        for (slug, schema) in schemas {
            let entry = out.get_mut(*slug).expect("every slug has an entry");
            match check_filters(schema, std::slice::from_ref(f)) {
                Ok(mut checked) => {
                    used = true;
                    entry.0.append(&mut checked);
                }
                Err(m) => {
                    if describe(schema, &f.column).is_ok() && first_error.is_none() {
                        first_error = Some(m);
                    }
                    entry.1.push(f.column.clone());
                }
            }
        }
        if !used && !schemas.is_empty() {
            return Err(AppError::field(
                "filters",
                first_error.unwrap_or_else(|| {
                    format!("No chart on this dashboard has a '{}' column", f.column)
                }),
            ));
        }
    }
    Ok(out)
}

/// The dashboard with every chart worked out over the records `filters` keep
/// (each filter only on the tables that have its column).
pub async fn build(
    pool: &PgPool,
    id: Uuid,
    tz: &str,
    filters: &[Filter],
) -> AppResult<SharedDashboard> {
    build_scoped(pool, id, tz, filters, ChartScope::Live).await
}

/// [`build`] over the live charts or one draft's.
pub async fn build_scoped(
    pool: &PgPool,
    id: Uuid,
    tz: &str,
    filters: &[Filter],
    scope: ChartScope,
) -> AppResult<SharedDashboard> {
    let info = info(pool, id).await?;

    let rows: Vec<(DashboardChart, String)> = {
        let charts = sqlx::query_as::<_, DashboardChart>(&format!(
            "SELECT {} FROM dashboard_charts WHERE {} ORDER BY position, created_at",
            CHART_COLUMNS, SHARED_CHARTS
        ))
        .bind(id)
        .bind(scope.draft_id())
        .fetch_all(pool)
        .await?;
        let slugs: HashMap<Uuid, String> = sqlx::query_as::<_, (Uuid, String)>(
            "SELECT id, slug FROM item_types WHERE id = ANY($1)",
        )
        .bind(charts.iter().map(|c| c.item_type_id).collect::<Vec<_>>())
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
        charts
            .into_iter()
            .filter_map(|c| slugs.get(&c.item_type_id).cloned().map(|s| (c, s)))
            .collect()
    };

    // Work out each table's charts together so its records load once
    let mut order: Vec<String> = Vec::new();
    let mut by_table: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, (_, slug)) in rows.iter().enumerate() {
        by_table
            .entry(slug.clone())
            .or_insert_with(|| {
                order.push(slug.clone());
                Vec::new()
            })
            .push(i);
    }
    let mut tables = Vec::with_capacity(order.len());
    for slug in &order {
        let item_type = get_item_type_by_slug(pool, slug).await?;
        let schema = Schema::load(pool, item_type.id).await?;
        tables.push((item_type, schema));
    }
    let split = split_filters(
        &tables
            .iter()
            .map(|(t, s)| (t.slug.as_str(), s))
            .collect::<Vec<_>>(),
        filters,
    )?;

    // Commentary values over a table on this dashboard follow its share of the filters
    let note_filters: HashMap<Uuid, Vec<Filter>> = tables
        .iter()
        .map(|(t, _)| (t.id, split[&t.slug].0.clone()))
        .collect();
    let mut data: Vec<Option<SharedChart>> = (0..rows.len()).map(|_| None).collect();
    let mut rows: Vec<Option<DashboardChart>> = rows.into_iter().map(|(c, _)| Some(c)).collect();
    for (item_type, schema) in &tables {
        let (applied, skipped) = &split[&item_type.slug];
        let records = engine::load_records(pool, item_type, schema.fields()).await?;
        let mut columns = Columns::new(pool, schema, &records);
        let shown = columns
            .filter(applied)
            .await?
            .map_err(|m| AppError::field("filters", m))?;
        let codes: Option<Vec<String>> =
            (!applied.is_empty()).then(|| shown.iter().map(|r| r.code.clone()).collect());
        for &i in &by_table[&item_type.slug] {
            let chart = rows[i].take().expect("each chart is worked out once");
            let value = if chart.kind == "line" {
                line_data(pool, item_type.id, &chart.config, codes.as_deref(), tz).await?
            } else if chart.kind == "history" {
                match history_chart(item_type, schema, &mut columns, &shown, &chart.config, tz)
                    .await?
                {
                    Ok(v) => v,
                    Err(message) => problem(&message),
                }
            } else if chart.kind == notes::KIND {
                let versions = chart.source_chart_id.unwrap_or(chart.id);
                notes::data(pool, Some(versions), &chart.config, &note_filters).await?
            } else {
                match chart_data(&mut columns, &shown, &chart.kind, &chart.config).await? {
                    Ok(v) => v,
                    Err(message) => problem(&message),
                }
            };
            data[i] = Some(SharedChart {
                chart,
                type_slug: item_type.slug.clone(),
                type_name: item_type.name.clone(),
                type_icon: item_type.icon.clone(),
                filters: applied.clone(),
                skipped_filters: skipped.clone(),
                data: value,
            });
        }
    }

    Ok(SharedDashboard {
        info,
        filters: filters.to_vec(),
        charts: data.into_iter().flatten().collect(),
        draft: None,
        open_draft: None,
    })
}

/// `GET /api/dashboards/{id}/values?column=`: the values a column holds across
/// every table on the dashboard that has it, merged by key, for picking
/// dashboard filter values.
pub async fn dashboard_values(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Query(query): Query<ValuesQuery>,
) -> AppResult<Json<Value>> {
    info(&pool, id).await?;
    let slugs: Vec<String> = sqlx::query_scalar(
        r#"SELECT t.slug FROM dashboard_charts c JOIN item_types t ON t.id = c.item_type_id
           WHERE c.dashboard_id = $1 AND (c.draft_id IS NULL OR c.draft_id IN
               (SELECT id FROM design_drafts WHERE dashboard_id = $1 AND state IN ('draft', 'in_review')))
           GROUP BY t.slug ORDER BY min(c.position)"#,
    )
    .bind(id)
    .fetch_all(&pool)
    .await?;
    let mut merged: Vec<(Value, Value, u64)> = Vec::new();
    let mut first_error = None;
    let mut found = false;
    for slug in slugs {
        match super::values_of(&pool, &slug, &query).await {
            Ok(values) => {
                found = true;
                for v in values {
                    let count = v["count"].as_u64().unwrap_or(0);
                    match merged.iter_mut().find(|m| m.0 == v["key"]) {
                        Some(m) => m.2 += count,
                        None => merged.push((v["key"].clone(), v["label"].clone(), count)),
                    }
                }
            }
            Err(e @ AppError::Validation(_)) => {
                first_error.get_or_insert(e);
            }
            Err(e) => return Err(e),
        }
    }
    if !found {
        return Err(first_error.unwrap_or_else(|| {
            AppError::field("column", "No chart on this dashboard has that column")
        }));
    }
    // Blank last, as on a table's own values list
    merged.sort_by_key(|m| m.0.is_null());
    Ok(Json(Value::Array(
        merged
            .into_iter()
            .map(|(key, label, count)| json!({ "key": key, "label": label, "count": count }))
            .collect(),
    )))
}

/// `PATCH /api/dashboards/{id}` `{ name?, description? }`
pub async fn update_dashboard(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Query(dq): DraftParam,
    Json(input): Json<DashboardInput>,
) -> AppResult<Json<DashboardInfo>> {
    let mut tx = pool.begin().await?;
    let (scope, _) =
        design::write_scope(&mut tx, policy, &dq, Target::Dashboard(id), &actor).await?;
    if let ChartScope::Draft(draft_id) = scope {
        let mut patch = serde_json::Map::new();
        if input.name.is_some() {
            let name = clean_name(input.name.as_deref())?;
            name_taken(&mut tx, &name, Some(id)).await?;
            patch.insert("name".into(), json!(name));
        }
        if let Some(description) = &input.description {
            patch.insert(
                "description".into(),
                json!(clean_description(description.as_deref())?),
            );
        }
        design::merge_content(&mut tx, draft_id, Value::Object(patch)).await?;
        tx.commit().await?;
        let mut out = info(&pool, id).await?;
        let mut conn = pool.acquire().await?;
        let draft = design::draft_for_read(&mut conn, draft_id).await?;
        if let Some(name) = draft.content["name"].as_str() {
            out.name = name.to_string();
        }
        if let Some(description) = draft.content.get("description") {
            out.description = description.as_str().map(String::from);
        }
        return Ok(Json(out));
    }
    lock(&mut tx, id).await?;
    if input.name.is_some() {
        let name = clean_name(input.name.as_deref())?;
        name_taken(&mut tx, &name, Some(id)).await?;
        sqlx::query("UPDATE dashboards SET name = $2 WHERE id = $1")
            .bind(id)
            .bind(&name)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(description) = &input.description {
        sqlx::query("UPDATE dashboards SET description = $2 WHERE id = $1")
            .bind(id)
            .bind(clean_description(description.as_deref())?)
            .execute(&mut *tx)
            .await?;
    }
    touch(&mut tx, id).await?;
    insert_outbox(
        &mut tx,
        "dashboard",
        id,
        "DASHBOARD_CHANGED",
        json!({ "name": input.name, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(info(&pool, id).await?))
}

/// `DELETE /api/dashboards/{id}` (its charts go with it; tables' own charts stay)
pub async fn delete_dashboard(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let mut tx = pool.begin().await?;
    lock(&mut tx, id).await?;
    if policy.approvals {
        design::check_can_delete_dashboard(&mut tx, id, &actor).await?;
    }
    sqlx::query("DELETE FROM dashboards WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    insert_outbox(
        &mut tx,
        "dashboard",
        id,
        "DASHBOARD_DELETED",
        json!({ "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "deleted": id })))
}

// ---------------------------------------------------------------- Charts

async fn fetch_chart(
    conn: &mut PgConnection,
    dashboard_id: Uuid,
    chart_id: Uuid,
    scope: ChartScope,
) -> AppResult<DashboardChart> {
    sqlx::query_as::<_, DashboardChart>(&format!(
        "SELECT {} FROM dashboard_charts WHERE {} AND id = $3 FOR UPDATE",
        CHART_COLUMNS, SHARED_CHARTS
    ))
    .bind(dashboard_id)
    .bind(scope.draft_id())
    .bind(chart_id)
    .fetch_optional(conn)
    .await?
    .ok_or_else(|| AppError::NotFound("Chart not found".into()))
}

/// `POST /api/dashboards/{id}/charts` `{ table, title, kind, config }`
pub async fn add_chart(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Query(dq): DraftParam,
    Json(input): Json<SharedChartInput>,
) -> AppResult<Json<DashboardChart>> {
    let slug = input
        .table
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::field("table", "Pick the table the chart counts"))?;
    let item_type = match get_item_type_by_slug(&pool, slug).await {
        Err(AppError::NotFound(_)) => {
            return Err(AppError::field("table", "That table doesn't exist"))
        }
        other => other?,
    };
    let schema = Schema::load(&pool, item_type.id).await?;
    let (title, config) = validate_any(&pool, &input.chart, &schema).await?;

    let mut tx = pool.begin().await?;
    let (scope, _) =
        design::write_scope(&mut tx, policy, &dq, Target::Dashboard(id), &actor).await?;
    lock(&mut tx, id).await?;
    let (count, next): (i64, i32) = sqlx::query_as(&format!(
        "SELECT count(*), COALESCE(max(position) + 1, 0) FROM dashboard_charts WHERE {}",
        SHARED_CHARTS
    ))
    .bind(id)
    .bind(scope.draft_id())
    .fetch_one(&mut *tx)
    .await?;
    if count >= MAX_CHARTS {
        return Err(AppError::Conflict(format!(
            "A dashboard holds at most {} charts",
            MAX_CHARTS
        )));
    }
    let chart = sqlx::query_as::<_, DashboardChart>(&format!(
        r#"INSERT INTO dashboard_charts (id, item_type_id, dashboard_id, title, kind, config, position, created_by_id, draft_id)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING {}"#,
        CHART_COLUMNS
    ))
    .bind(Uuid::now_v7())
    .bind(item_type.id)
    .bind(id)
    .bind(&title)
    .bind(&input.chart.kind)
    .bind(&config)
    .bind(next)
    .bind(actor.id)
    .bind(scope.draft_id())
    .fetch_one(&mut *tx)
    .await?;
    if let ChartScope::Draft(draft_id) = scope {
        design::touch(&mut tx, draft_id).await?;
        tx.commit().await?;
        return Ok(Json(chart));
    }
    if chart.kind == notes::KIND {
        notes::record_version(&mut tx, chart.id, &chart.title, &chart.config, &actor).await?;
    }
    touch(&mut tx, id).await?;
    insert_outbox(
        &mut tx,
        "dashboard",
        id,
        "DASHBOARD_CHART_ADDED",
        json!({ "chart_id": chart.id, "table": item_type.slug, "kind": chart.kind, "config": chart.config, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(chart))
}

/// `PATCH /api/dashboards/{id}/charts/{chart_id}` `{ title, kind, config }`;
/// the chart keeps its table.
pub async fn update_shared_chart(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path((id, chart_id)): Path<(Uuid, Uuid)>,
    Query(dq): DraftParam,
    Json(input): Json<SharedChartInput>,
) -> AppResult<Json<DashboardChart>> {
    let mut tx = pool.begin().await?;
    let (scope, _) =
        design::write_scope(&mut tx, policy, &dq, Target::Dashboard(id), &actor).await?;
    lock(&mut tx, id).await?;
    let existing = fetch_chart(&mut tx, id, chart_id, scope).await?;
    let schema = Schema::load(&pool, existing.item_type_id).await?;
    let (title, config) = validate_any(&pool, &input.chart, &schema).await?;
    let chart = sqlx::query_as::<_, DashboardChart>(&format!(
        r#"UPDATE dashboard_charts SET title = $2, kind = $3, config = $4, updated_at = now()
           WHERE id = $1 RETURNING {}"#,
        CHART_COLUMNS
    ))
    .bind(chart_id)
    .bind(&title)
    .bind(&input.chart.kind)
    .bind(&config)
    .fetch_one(&mut *tx)
    .await?;
    if let ChartScope::Draft(draft_id) = scope {
        design::touch(&mut tx, draft_id).await?;
        tx.commit().await?;
        return Ok(Json(chart));
    }
    if chart.kind == notes::KIND {
        notes::record_version(&mut tx, chart.id, &chart.title, &chart.config, &actor).await?;
    }
    touch(&mut tx, id).await?;
    insert_outbox(
        &mut tx,
        "dashboard",
        id,
        "DASHBOARD_CHART_CHANGED",
        json!({ "chart_id": chart.id, "kind": chart.kind, "config": chart.config, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(chart))
}

/// `DELETE /api/dashboards/{id}/charts/{chart_id}`
pub async fn delete_shared_chart(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path((id, chart_id)): Path<(Uuid, Uuid)>,
    Query(dq): DraftParam,
) -> AppResult<Json<Value>> {
    let mut tx = pool.begin().await?;
    let (scope, _) =
        design::write_scope(&mut tx, policy, &dq, Target::Dashboard(id), &actor).await?;
    lock(&mut tx, id).await?;
    fetch_chart(&mut tx, id, chart_id, scope).await?;
    sqlx::query("DELETE FROM dashboard_charts WHERE id = $1")
        .bind(chart_id)
        .execute(&mut *tx)
        .await?;
    if let ChartScope::Draft(draft_id) = scope {
        design::touch(&mut tx, draft_id).await?;
        tx.commit().await?;
        return Ok(Json(json!({ "deleted": chart_id })));
    }
    touch(&mut tx, id).await?;
    insert_outbox(
        &mut tx,
        "dashboard",
        id,
        "DASHBOARD_CHART_REMOVED",
        json!({ "chart_id": chart_id, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "deleted": chart_id })))
}

/// `PUT /api/dashboards/{id}/order` `{ chart_ids }`: must name each chart once.
pub async fn reorder_shared_charts(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Query(dq): DraftParam,
    Json(input): Json<ReorderInput>,
) -> AppResult<Json<Value>> {
    let mut tx = pool.begin().await?;
    let (scope, _) =
        design::write_scope(&mut tx, policy, &dq, Target::Dashboard(id), &actor).await?;
    lock(&mut tx, id).await?;
    let existing: Vec<Uuid> = sqlx::query_scalar(&format!(
        "SELECT id FROM dashboard_charts WHERE {}",
        SHARED_CHARTS
    ))
    .bind(id)
    .bind(scope.draft_id())
    .fetch_all(&mut *tx)
    .await?;
    let given: std::collections::HashSet<Uuid> = input.chart_ids.iter().copied().collect();
    if given.len() != input.chart_ids.len()
        || given
            != existing
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
    {
        return Err(AppError::Conflict(
            "The dashboard changed; reload and try again".into(),
        ));
    }
    for (position, chart) in input.chart_ids.iter().enumerate() {
        sqlx::query("UPDATE dashboard_charts SET position = $2 WHERE id = $1")
            .bind(chart)
            .bind(position as i32)
            .execute(&mut *tx)
            .await?;
    }
    if let ChartScope::Draft(draft_id) = scope {
        design::touch(&mut tx, draft_id).await?;
        tx.commit().await?;
        return Ok(Json(json!({ "chart_ids": input.chart_ids })));
    }
    touch(&mut tx, id).await?;
    insert_outbox(
        &mut tx,
        "dashboard",
        id,
        "DASHBOARD_REORDERED",
        json!({ "chart_ids": input.chart_ids, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "chart_ids": input.chart_ids })))
}

/// `POST /api/dashboards/{id}/draft`: open (or resume) the acting person's
/// draft of this dashboard.
pub async fn open_dashboard_draft(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> AppResult<Json<DraftInfo>> {
    let mut tx = pool.begin().await?;
    let draft = design::open_draft(&mut tx, Target::Dashboard(id), &actor).await?;
    let info = design::draft_info(&mut tx, &draft).await?;
    tx.commit().await?;
    Ok(Json(info))
}
