//! Per-table dashboards. Each table keeps a list of saved charts; the
//! dashboard endpoint returns them with the numbers behind each one, worked
//! out on request over the table's current records (latest revision, not
//! Obsolete) and, for progress charts, its audit trail. The numbers
//! themselves are worked out in [`engine`].
//!
//! Chart kinds and their `config` (every kind but `line` also takes
//! `filters`, a list of [`engine::Filter`]):
//! - `bar` / `pie` / `table`: `{ group_by, step?, split_by?, split_step?,
//!   measure, value_field? }`. `group_by` is a column key or
//!   `lifecycle_state`; date columns group by `step` (day, week, month,
//!   quarter, year). `measure` is `count` (default), `sum`, `avg`, `min` or
//!   `max` of the number column `value_field`. `split_by` (bar and table
//!   only) splits each bar into stacked parts or each row into columns.
//! - `trend`: as `bar` but `group_by` must be a date column; drawn as lines,
//!   optionally `cumulative` (count and sum only).
//! - `scatter`: `{ x_field, y_field, color_by? }`, number or date columns.
//! - `kpi`: `{ measure, value_field? }`, one number.
//! - `line`: `{ series, cumulative }`. `series` is any of `created`,
//!   `submitted`, `released`; one point per day from the first event to today.
//! - `note`: commentary with live values and a red/amber/green flag; see [`notes`].

pub mod engine;
pub mod history;
pub mod notes;
pub mod reports;
pub mod shared;

use std::collections::{HashMap, HashSet};

use axum::{
    extract::{Path, Query, State},
    Extension, Json,
};
use chrono::{DateTime, Days, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::actor::Actor;
use crate::audit::insert_outbox;
use crate::data_quality::find_violations;
use crate::design::{
    self, ChartScope, DesignPolicy, DraftInfo, DraftParam, DraftQuery, OpenDraftInfo, Target,
};
use crate::error::{AppError, AppResult};
use crate::models::ItemType;
use crate::routes::items::hydrate::get_item_type_by_slug;
use engine::{
    check_filters, describe, parse_filters, Columns, DateStep, Dimension, Filter, Kind, Measure,
    Metric, Record, Schema, OTHER_KEY,
};

pub use engine::LIFECYCLE_KEY;
const MAX_CHARTS: i64 = 24;
/// Progress charts show at most this many days; earlier events form the baseline.
const MAX_DAYS: u64 = 365;
const KINDS: [&str; 9] = [
    "bar", "pie", "table", "trend", "scatter", "kpi", "line", "history", "note",
];
const SERIES: [(&str, &str); 3] = [
    ("created", "Created"),
    ("submitted", "Submitted for review"),
    ("released", "Released"),
];

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct DashboardChart {
    pub id: Uuid,
    pub item_type_id: Uuid,
    pub title: String,
    pub kind: String,
    pub config: Value,
    pub position: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// In a draft: the live chart this row copies (None = added by the draft)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_chart_id: Option<Uuid>,
}

const CHART_COLUMNS: &str =
    "id, item_type_id, title, kind, config, position, created_at, updated_at, source_chart_id";

/// A table tab's chart rows, live or one draft's (`$1` table id, `$2` draft id or NULL).
const TABLE_CHARTS: &str =
    "item_type_id = $1 AND dashboard_id IS NULL AND draft_id IS NOT DISTINCT FROM $2";

#[derive(Debug, Deserialize)]
pub struct ChartInput {
    pub title: String,
    pub kind: String,
    #[serde(default)]
    pub config: Value,
}

#[derive(Serialize)]
pub struct DashboardSummary {
    pub records: i64,
    pub draft: i64,
    pub in_review: i64,
    pub released: i64,
    pub clean_pct: f64,
}

#[derive(Serialize)]
pub struct ChartWithData {
    #[serde(flatten)]
    pub chart: DashboardChart,
    pub data: Value,
}

#[derive(Serialize)]
pub struct Dashboard {
    pub summary: DashboardSummary,
    pub charts: Vec<ChartWithData>,
    /// With `?draft=`: the draft being shown
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<DraftInfo>,
    /// Someone's open draft of this dashboard (live view only)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_draft: Option<OpenDraftInfo>,
}

#[derive(Debug, Deserialize)]
pub struct FiltersQuery {
    /// IANA time zone for the day buckets of progress charts; UTC if absent or unknown
    pub tz: Option<String>,
    /// Dashboard filters, a JSON list of [`engine::Filter`], applied to every chart
    pub filters: Option<String>,
    /// Show this design draft's charts instead of the live ones
    pub draft: Option<Uuid>,
}

/// Dashboard filters from the query string, checked against the table.
fn query_filters(raw: Option<&str>, schema: &Schema) -> AppResult<Vec<Filter>> {
    let Some(raw) = raw.filter(|r| !r.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    let value: Value = serde_json::from_str(raw)
        .map_err(|_| AppError::field("filters", "Filters must be a JSON list"))?;
    let filters = parse_filters(&value).map_err(|m| AppError::field("filters", m))?;
    check_filters(schema, &filters).map_err(|m| AppError::field("filters", m))
}

// ---------------------------------------------------------------- Reads

/// `GET /api/item-types/{slug}/dashboard?tz=&filters=`
pub async fn get_dashboard(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(query): Query<FiltersQuery>,
) -> AppResult<Json<Dashboard>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let schema = Schema::load(&pool, item_type.id).await?;
    let tz = resolve_tz(&pool, query.tz.as_deref()).await?;
    let filters = query_filters(query.filters.as_deref(), &schema)?;

    let records = engine::load_records(&pool, &item_type, schema.fields()).await?;
    let mut columns = Columns::new(&pool, &schema, &records);
    let shown = columns
        .filter(&filters)
        .await?
        .map_err(|m| AppError::field("filters", m))?;
    let summary = summarize(&pool, item_type.id, &shown).await?;
    // Progress lines follow the records the filters keep
    let codes: Option<Vec<String>> =
        (!filters.is_empty()).then(|| shown.iter().map(|r| r.code.clone()).collect());

    let target = Target::TableDashboard(item_type.id);
    let mut conn = pool.acquire().await?;
    let (scope, draft) =
        design::read_scope(&mut conn, &DraftQuery { draft: query.draft }, target).await?;
    let draft = match draft {
        Some(d) => Some(design::draft_info(&mut conn, &d).await?),
        None => None,
    };
    let open_draft = match scope {
        ChartScope::Live => design::open_draft_info(&mut conn, target).await?,
        ChartScope::Draft(_) => None,
    };
    drop(conn);
    let charts = sqlx::query_as::<_, DashboardChart>(&format!(
        "SELECT {} FROM dashboard_charts WHERE {} ORDER BY position, created_at",
        CHART_COLUMNS, TABLE_CHARTS
    ))
    .bind(item_type.id)
    .bind(scope.draft_id())
    .fetch_all(&pool)
    .await?;

    let mut out = Vec::with_capacity(charts.len());
    for chart in charts {
        let data = if chart.kind == "line" {
            line_data(&pool, item_type.id, &chart.config, codes.as_deref(), &tz).await?
        } else if chart.kind == "history" {
            match history_chart(
                &item_type,
                &schema,
                &mut columns,
                &shown,
                &chart.config,
                &tz,
            )
            .await?
            {
                Ok(data) => data,
                Err(message) => problem(&message),
            }
        } else if chart.kind == notes::KIND {
            let dashboard = HashMap::from([(item_type.id, filters.clone())]);
            let versions = chart.source_chart_id.unwrap_or(chart.id);
            notes::data(&pool, Some(versions), &chart.config, &dashboard).await?
        } else {
            match chart_data(&mut columns, &shown, &chart.kind, &chart.config).await? {
                Ok(data) => data,
                Err(message) => problem(&message),
            }
        };
        out.push(ChartWithData { chart, data });
    }
    Ok(Json(Dashboard {
        summary,
        charts: out,
        draft,
        open_draft,
    }))
}

async fn summarize(
    pool: &PgPool,
    item_type_id: Uuid,
    records: &[&Record],
) -> AppResult<DashboardSummary> {
    let count = |state: &str| records.iter().filter(|r| r.state == state).count() as i64;
    let dirty: HashSet<Uuid> = find_violations(pool, item_type_id)
        .await?
        .into_iter()
        .map(|v| v.item_id)
        .collect();
    let total = records.len() as i64;
    let clean = records.iter().filter(|r| !dirty.contains(&r.id)).count() as i64;
    Ok(DashboardSummary {
        records: total,
        draft: count("Draft"),
        in_review: count("InReview"),
        released: count("Released"),
        clean_pct: if total == 0 {
            100.0
        } else {
            (clean as f64 * 1000.0 / total as f64).round() / 10.0
        },
    })
}

/// A valid time zone name, else UTC.
async fn resolve_tz(pool: &PgPool, tz: Option<&str>) -> AppResult<String> {
    let Some(tz) = tz.map(str::trim).filter(|t| !t.is_empty() && t.len() <= 64) else {
        return Ok("UTC".into());
    };
    let known: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $1)")
            .bind(tz)
            .fetch_one(pool)
            .await?;
    Ok(if known { tz.to_string() } else { "UTC".into() })
}

fn problem(message: &str) -> Value {
    json!({ "problem": message })
}

fn step(config: &Value, key: &str) -> Option<DateStep> {
    DateStep::parse(config[key].as_str()).ok()
}

/// The data for one saved chart (any kind but `line`) over `dashboard`, the
/// records the dashboard filters keep; a message when a column is gone.
async fn chart_data(
    columns: &mut Columns<'_>,
    dashboard: &[&Record],
    kind: &str,
    config: &Value,
) -> AppResult<Result<Value, String>> {
    macro_rules! try_col {
        ($e:expr) => {
            match $e.await? {
                Ok(v) => v,
                Err(m) => return Ok(Err(m)),
            }
        };
    }
    let filters = parse_filters(&config["filters"]).unwrap_or_default();
    let own = try_col!(columns.filter(&filters));
    let own_ids: HashSet<Uuid> = own.iter().map(|r| r.id).collect();
    let records: Vec<&Record> = dashboard
        .iter()
        .copied()
        .filter(|r| own_ids.contains(&r.id))
        .collect();

    let measure = Measure::parse(config["measure"].as_str()).unwrap_or(Measure::Count);
    let value_column = match (measure, config["value_field"].as_str()) {
        (Measure::Count, _) | (_, None) => None,
        (_, Some(key)) => Some(try_col!(columns.get(key))),
    };
    let metric = Metric {
        measure,
        column: value_column.as_deref(),
    };

    Ok(Ok(match kind {
        "kpi" => engine::kpi(&records, &metric),
        "scatter" => {
            let x = try_col!(columns.get(config["x_field"].as_str().unwrap_or_default()));
            let y = try_col!(columns.get(config["y_field"].as_str().unwrap_or_default()));
            let color = match config["color_by"].as_str() {
                Some(key) => Some(try_col!(columns.dimension(key, step(config, "color_step")))),
                None => None,
            };
            engine::scatter(&records, &x, &y, color.as_ref())
        }
        _ => {
            let group_by = config["group_by"].as_str().unwrap_or_default();
            let group = try_col!(columns.dimension(group_by, step(config, "step")));
            let split = match config["split_by"].as_str() {
                Some(key) => Some(try_col!(columns.dimension(key, step(config, "split_step")))),
                None => None,
            };
            match engine::grouped(&records, &group, split.as_ref(), &metric) {
                Ok(data) => data,
                Err(m) => return Ok(Err(m)),
            }
        }
    }))
}

/// A `history` chart over the records the dashboard and the chart's own
/// filters keep now (see [`history`]).
async fn history_chart(
    item_type: &ItemType,
    schema: &Schema,
    columns: &mut Columns<'_>,
    dashboard: &[&Record],
    config: &Value,
    tz: &str,
) -> AppResult<Result<Value, String>> {
    let filters = parse_filters(&config["filters"]).unwrap_or_default();
    let own = match columns.filter(&filters).await? {
        Ok(own) => own,
        Err(m) => return Ok(Err(m)),
    };
    let own_ids: HashSet<Uuid> = own.iter().map(|r| r.id).collect();
    let codes: Vec<String> = dashboard
        .iter()
        .filter(|r| own_ids.contains(&r.id))
        .map(|r| r.code.clone())
        .collect();
    history::data(
        columns.pool(),
        item_type.id,
        item_type.is_external,
        schema,
        config,
        &codes,
        tz,
    )
    .await
}

async fn line_data(
    pool: &PgPool,
    item_type_id: Uuid,
    config: &Value,
    codes: Option<&[String]>,
    tz: &str,
) -> AppResult<Value> {
    let series: Vec<String> = config["series"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let cumulative = config["cumulative"].as_bool().unwrap_or(true);
    progress_data(pool, item_type_id, &series, cumulative, codes, tz).await
}

/// Daily counts of created / submitted / released records, from the audit
/// log; only the records `codes` names when given.
async fn progress_data(
    pool: &PgPool,
    item_type_id: Uuid,
    series: &[String],
    cumulative: bool,
    codes: Option<&[String]>,
    tz: &str,
) -> AppResult<Value> {
    let rows: Vec<(NaiveDate, String, i64)> = sqlx::query_as(
        r#"SELECT d, s, count(*) FROM (
               SELECT (a.changed_at AT TIME ZONE $2)::date AS d,
                      CASE WHEN a.action = 'CREATE'
                             OR (a.action = 'IMPORT' AND a.old_value IS NULL) THEN 'created'
                           WHEN a.action = 'SUBMIT' THEN 'submitted'
                           WHEN a.action IN ('RELEASE', 'APPROVE') THEN 'released'
                      END AS s
               FROM audit_logs a JOIN items i ON i.id = a.item_id
               WHERE i.item_type_id = $1
                 AND a.action IN ('CREATE', 'IMPORT', 'SUBMIT', 'RELEASE', 'APPROVE')
                 AND ($3::text[] IS NULL OR i.item_code = ANY($3))
           ) e
           WHERE s IS NOT NULL
           GROUP BY d, s"#,
    )
    .bind(item_type_id)
    .bind(tz)
    .bind(codes)
    .fetch_all(pool)
    .await?;
    let today: NaiveDate = sqlx::query_scalar("SELECT (now() AT TIME ZONE $1)::date")
        .bind(tz)
        .fetch_one(pool)
        .await?;

    let wanted: Vec<(&str, &str)> = SERIES
        .iter()
        .copied()
        .filter(|(k, _)| series.iter().any(|s| s == k))
        .collect();
    let first = rows
        .iter()
        .filter(|(_, s, _)| wanted.iter().any(|(k, _)| k == s))
        .map(|(d, _, _)| *d)
        .min()
        .unwrap_or(today);
    let start = first.max(today - Days::new(MAX_DAYS - 1)).min(today);
    let mut dates = Vec::new();
    let mut day = start;
    while day <= today {
        dates.push(day);
        day = day + Days::new(1);
    }

    let out: Vec<Value> = wanted
        .iter()
        .map(|(key, label)| {
            let mut per_day: HashMap<NaiveDate, i64> = HashMap::new();
            let mut baseline = 0;
            for (d, s, n) in &rows {
                if s != key {
                    continue;
                }
                if *d < start {
                    baseline += n;
                } else {
                    *per_day.entry(*d).or_default() += n;
                }
            }
            let mut running = if cumulative { baseline } else { 0 };
            let values: Vec<i64> = dates
                .iter()
                .map(|d| {
                    let n = per_day.get(d).copied().unwrap_or(0);
                    if cumulative {
                        running += n;
                        running
                    } else {
                        n
                    }
                })
                .collect();
            json!({ "key": key, "label": label, "values": values })
        })
        .collect();
    Ok(json!({
        "cumulative": cumulative,
        "dates": dates.iter().map(|d| d.to_string()).collect::<Vec<_>>(),
        "series": out,
    }))
}

#[derive(Debug, Deserialize)]
pub struct BucketQuery {
    pub group_by: String,
    pub step: Option<String>,
    /// The bucket's key; absent for the blank bucket
    pub key: Option<String>,
    pub split_by: Option<String>,
    pub split_step: Option<String>,
    /// The part's key within the bucket; absent for blank
    pub split_key: Option<String>,
    /// The chart's and the dashboard's filters together, as a JSON list
    pub filters: Option<String>,
}

/// `GET /api/item-types/{slug}/dashboard/records?group_by=&step=&key=&split_by=&split_step=&split_key=&filters=`:
/// ids of the current records in one bar, slice or stacked part (the blank
/// bucket when a key is absent).
pub async fn bucket_records(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(query): Query<BucketQuery>,
) -> AppResult<Json<Vec<Uuid>>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let schema = Schema::load(&pool, item_type.id).await?;
    let filters = query_filters(query.filters.as_deref(), &schema)?;
    let parse_step = |s: &Option<String>, field: &str| {
        s.as_deref()
            .map(|s| DateStep::parse(Some(s)).map_err(|m| AppError::field(field, m)))
            .transpose()
    };
    let group_step = parse_step(&query.step, "step")?;
    let split_step = parse_step(&query.split_step, "split_step")?;

    let records = engine::load_records(&pool, &item_type, schema.fields()).await?;
    let mut columns = Columns::new(&pool, &schema, &records);
    let mut shown = columns
        .filter(&filters)
        .await?
        .map_err(|m| AppError::field("filters", m))?;
    let wanted = |k: &Option<String>| vec![k.clone().filter(|k| !k.is_empty())];
    let group: Dimension = columns
        .dimension(&query.group_by, group_step)
        .await?
        .map_err(|m| AppError::field("group_by", m))?;
    shown.retain(|r| group.matches(r.id, &wanted(&query.key)));
    if let Some(split_by) = &query.split_by {
        if query.split_key.as_deref() == Some(OTHER_KEY) {
            return Err(AppError::field("split_key", "Pick a named part, not Other"));
        }
        let split = columns
            .dimension(split_by, split_step)
            .await?
            .map_err(|m| AppError::field("split_by", m))?;
        shown.retain(|r| split.matches(r.id, &wanted(&query.split_key)));
    }
    Ok(Json(shown.iter().map(|r| r.id).collect()))
}

#[derive(Debug, Deserialize)]
pub struct PreviewInput {
    pub kind: String,
    #[serde(default)]
    pub config: Value,
}

/// `POST /api/item-types/{slug}/dashboard/preview?tz=&filters=` `{ kind, config }`:
/// the data an unsaved chart would show, checked like a saved one. Used for
/// the chart builder's live preview and for drilling into a bar.
pub async fn preview_chart(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(query): Query<FiltersQuery>,
    Json(input): Json<PreviewInput>,
) -> AppResult<Json<Value>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let schema = Schema::load(&pool, item_type.id).await?;
    let (_, config) = validate_any(
        &pool,
        &ChartInput {
            title: "Preview".into(),
            kind: input.kind.clone(),
            config: input.config,
        },
        &schema,
    )
    .await?;
    let filters = query_filters(query.filters.as_deref(), &schema)?;
    if input.kind == notes::KIND {
        let dashboard = HashMap::from([(item_type.id, filters.clone())]);
        let data = notes::data(&pool, None, &config, &dashboard).await?;
        return Ok(Json(json!({ "config": config, "data": data })));
    }
    let records = engine::load_records(&pool, &item_type, schema.fields()).await?;
    let mut columns = Columns::new(&pool, &schema, &records);
    let shown = columns
        .filter(&filters)
        .await?
        .map_err(|m| AppError::field("filters", m))?;
    let data = if input.kind == "line" {
        let tz = resolve_tz(&pool, query.tz.as_deref()).await?;
        let codes: Option<Vec<String>> =
            (!filters.is_empty()).then(|| shown.iter().map(|r| r.code.clone()).collect());
        line_data(&pool, item_type.id, &config, codes.as_deref(), &tz).await?
    } else if input.kind == "history" {
        let tz = resolve_tz(&pool, query.tz.as_deref()).await?;
        match history_chart(&item_type, &schema, &mut columns, &shown, &config, &tz).await? {
            Ok(data) => data,
            Err(message) => problem(&message),
        }
    } else {
        match chart_data(&mut columns, &shown, &input.kind, &config).await? {
            Ok(data) => data,
            Err(message) => problem(&message),
        }
    };
    Ok(Json(json!({ "config": config, "data": data })))
}

#[derive(Debug, Deserialize)]
pub struct ValuesQuery {
    pub column: String,
    pub step: Option<String>,
}

/// `GET /api/item-types/{slug}/dashboard/values?column=&step=`: the values a
/// column holds across current records, with how many records hold each, in
/// chart order. For picking filter values.
pub async fn column_values(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(query): Query<ValuesQuery>,
) -> AppResult<Json<Value>> {
    Ok(Json(Value::Array(values_of(&pool, &slug, &query).await?)))
}

/// The values one table's column holds (see [`column_values`]).
pub(crate) async fn values_of(
    pool: &PgPool,
    slug: &str,
    query: &ValuesQuery,
) -> AppResult<Vec<Value>> {
    let item_type = get_item_type_by_slug(pool, slug).await?;
    let schema = Schema::load(pool, item_type.id).await?;
    let step = query
        .step
        .as_deref()
        .map(|s| DateStep::parse(Some(s)).map_err(|m| AppError::field("step", m)))
        .transpose()?;
    let records = engine::load_records(pool, &item_type, schema.fields()).await?;
    let mut columns = Columns::new(pool, &schema, &records);
    let dim = columns
        .dimension(&query.column, step)
        .await?
        .map_err(|m| AppError::field("column", m))?;
    if !dim.column.info.kind.groupable() {
        return Err(AppError::field("column", "Filter numbers by a range"));
    }
    let all: Vec<&Record> = records.iter().collect();
    let metric = Metric {
        measure: Measure::Count,
        column: None,
    };
    let data =
        engine::grouped(&all, &dim, None, &metric).map_err(|m| AppError::field("step", m))?;
    Ok(data["buckets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["count"].as_u64().unwrap_or(0) > 0)
        .map(|b| json!({ "key": b["key"], "label": b["label"], "count": b["count"] }))
        .collect())
}

// ---------------------------------------------------------------- Writes

/// Check one column reference in a chart's config.
fn column_of(
    fields: &Schema,
    config: &Value,
    key: &str,
    what: &str,
) -> AppResult<engine::ColumnInfo> {
    let value = config[key].as_str().unwrap_or_default();
    if value.is_empty() {
        return Err(AppError::field(key, format!("Pick a column {}", what)));
    }
    describe(fields, value).map_err(|m| AppError::field(key, m))
}

/// A grouping column: anything but numbers; dates also keep their step.
fn dimension_of(
    fields: &Schema,
    config: &Value,
    key: &str,
    step_key: &str,
    what: &str,
    out: &mut serde_json::Map<String, Value>,
) -> AppResult<engine::ColumnInfo> {
    let info = column_of(fields, config, key, what)?;
    if !info.kind.groupable() {
        return Err(AppError::field(
            key,
            format!(
                "'{}' can't be grouped: pick a text, choice, yes/no, link or date column",
                info.name
            ),
        ));
    }
    out.insert(key.into(), json!(info.key));
    if info.kind == Kind::Date {
        let step =
            DateStep::parse(config[step_key].as_str()).map_err(|m| AppError::field(step_key, m))?;
        out.insert(step_key.into(), json!(step.as_str()));
    }
    Ok(info)
}

/// [`validate_chart`], or [`notes::validate`] for commentary blocks.
pub(crate) async fn validate_any(
    pool: &PgPool,
    input: &ChartInput,
    fields: &Schema,
) -> AppResult<(String, Value)> {
    if input.kind != notes::KIND {
        return validate_chart(input, fields);
    }
    let title = input.title.trim().to_string();
    if title.is_empty() || title.chars().count() > 120 {
        return Err(AppError::field(
            "title",
            "Give the note a title (up to 120 characters)",
        ));
    }
    Ok((title, notes::validate(pool, &input.config).await?))
}

/// Check a chart against the table's columns; returns the normalized config.
fn validate_chart(input: &ChartInput, fields: &Schema) -> AppResult<(String, Value)> {
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err(AppError::field("title", "Give the chart a title"));
    }
    if title.chars().count() > 120 {
        return Err(AppError::field(
            "title",
            "Keep the title under 120 characters",
        ));
    }
    let kind = input.kind.as_str();
    if !KINDS.contains(&kind) {
        return Err(AppError::field(
            "kind",
            "Chart type must be bar, pie, table, trend, scatter, kpi, line, history or note",
        ));
    }
    let config = &input.config;
    if kind == "line" {
        let series: Vec<String> = config["series"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if series.is_empty() {
            return Err(AppError::field("series", "Pick at least one line to show"));
        }
        if let Some(bad) = series.iter().find(|s| !SERIES.iter().any(|(k, _)| k == s)) {
            return Err(AppError::field(
                "series",
                format!("Unknown line '{}': use created, submitted or released", bad),
            ));
        }
        // Keep the fixed order so each line keeps its colour
        let series: Vec<&str> = SERIES
            .iter()
            .map(|(k, _)| *k)
            .filter(|k| series.iter().any(|s| s == k))
            .collect();
        let cumulative = config["cumulative"].as_bool().unwrap_or(true);
        return Ok((title, json!({ "series": series, "cumulative": cumulative })));
    }

    let mut out = serde_json::Map::new();
    let filters = parse_filters(&config["filters"]).map_err(|m| AppError::field("filters", m))?;
    if kind == "history" {
        let filters = check_filters(fields, &filters).map_err(|m| AppError::field("filters", m))?;
        if !filters.is_empty() {
            out.insert("filters".into(), json!(filters));
        }
        if let Some(key) = config["group_by"].as_str().filter(|k| !k.is_empty()) {
            history::group_field(fields, key).map_err(|m| AppError::field("group_by", m))?;
            out.insert("group_by".into(), json!(key));
        }
        let measure = Measure::parse(config["measure"].as_str())
            .map_err(|m| AppError::field("measure", m))?;
        out.insert("measure".into(), json!(measure.as_str()));
        if measure != Measure::Count {
            let key = config["value_field"].as_str().unwrap_or_default();
            if key.is_empty() {
                return Err(AppError::field(
                    "value_field",
                    "Pick a number column to measure",
                ));
            }
            history::value_field(fields, key).map_err(|m| AppError::field("value_field", m))?;
            out.insert("value_field".into(), json!(key));
        }
        return Ok((title, Value::Object(out)));
    }
    let filters = check_filters(fields, &filters).map_err(|m| AppError::field("filters", m))?;
    if !filters.is_empty() {
        out.insert("filters".into(), json!(filters));
    }

    if kind == "scatter" {
        for (key, what) in [("x_field", "across"), ("y_field", "up the side")] {
            let info = column_of(fields, config, key, what)?;
            if !matches!(info.kind, Kind::Number | Kind::Date) {
                return Err(AppError::field(
                    key,
                    format!("'{}' isn't a number or date column", info.name),
                ));
            }
            out.insert(key.into(), json!(info.key));
        }
        if config["color_by"].as_str().is_some_and(|s| !s.is_empty()) {
            dimension_of(
                fields,
                config,
                "color_by",
                "color_step",
                "to colour by",
                &mut out,
            )?;
        }
        return Ok((title, Value::Object(out)));
    }

    // Measure: bar, pie, table, trend, kpi
    let measure =
        Measure::parse(config["measure"].as_str()).map_err(|m| AppError::field("measure", m))?;
    if kind == "pie" && !matches!(measure, Measure::Count | Measure::Sum) {
        return Err(AppError::field(
            "measure",
            "A pie shows parts of a whole: count or add up, or use a bar chart",
        ));
    }
    out.insert("measure".into(), json!(measure.as_str()));
    if measure != Measure::Count {
        let info = column_of(fields, config, "value_field", "to measure")
            .map_err(|_| AppError::field("value_field", "Pick a number column to measure"))?;
        if info.kind != Kind::Number {
            return Err(AppError::field(
                "value_field",
                "Pick a number column to measure",
            ));
        }
        out.insert("value_field".into(), json!(info.key));
    }
    if kind == "kpi" {
        return Ok((title, Value::Object(out)));
    }

    let group = dimension_of(fields, config, "group_by", "step", "to group by", &mut out)?;
    if kind == "trend" {
        if group.kind != Kind::Date {
            return Err(AppError::field(
                "group_by",
                "A trend runs along a date column: pick one",
            ));
        }
        let cumulative = config["cumulative"].as_bool().unwrap_or(false);
        if cumulative && !matches!(measure, Measure::Count | Measure::Sum) {
            return Err(AppError::field(
                "cumulative",
                "Running totals only work when counting or adding up",
            ));
        }
        out.insert("cumulative".into(), json!(cumulative));
    }
    let split = config["split_by"].as_str().is_some_and(|s| !s.is_empty());
    if split {
        if kind == "pie" {
            return Err(AppError::field(
                "split_by",
                "A pie can't be split: use a bar chart",
            ));
        }
        let info = dimension_of(
            fields,
            config,
            "split_by",
            "split_step",
            "to split by",
            &mut out,
        )?;
        if info.key == group.key && out.get("step") == out.get("split_step") {
            return Err(AppError::field(
                "split_by",
                "Split by a different column than the one you group by",
            ));
        }
    }
    Ok((title, Value::Object(out)))
}

async fn fetch_chart(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    chart_id: Uuid,
    scope: ChartScope,
) -> AppResult<DashboardChart> {
    sqlx::query_as::<_, DashboardChart>(&format!(
        "SELECT {} FROM dashboard_charts WHERE {} AND id = $3 FOR UPDATE",
        CHART_COLUMNS, TABLE_CHARTS
    ))
    .bind(item_type_id)
    .bind(scope.draft_id())
    .bind(chart_id)
    .fetch_optional(conn)
    .await?
    .ok_or_else(|| AppError::NotFound("Chart not found".into()))
}

/// `POST /api/item-types/{slug}/dashboard/charts`
pub async fn create_chart(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path(slug): Path<String>,
    Query(dq): DraftParam,
    Json(input): Json<ChartInput>,
) -> AppResult<Json<DashboardChart>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let schema = Schema::load(&pool, item_type.id).await?;
    let (title, config) = validate_any(&pool, &input, &schema).await?;

    let mut tx = pool.begin().await?;
    let target = Target::TableDashboard(item_type.id);
    let (scope, _) = design::write_scope(&mut tx, policy, &dq, target, &actor).await?;
    // Lock the table's row so two adds don't take the same position
    sqlx::query("SELECT id FROM item_types WHERE id = $1 FOR UPDATE")
        .bind(item_type.id)
        .execute(&mut *tx)
        .await?;
    let (count, next): (i64, i32) = sqlx::query_as(&format!(
        "SELECT count(*), COALESCE(max(position) + 1, 0) FROM dashboard_charts WHERE {}",
        TABLE_CHARTS
    ))
    .bind(item_type.id)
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
        r#"INSERT INTO dashboard_charts (id, item_type_id, title, kind, config, position, created_by_id, draft_id)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING {}"#,
        CHART_COLUMNS
    ))
    .bind(Uuid::now_v7())
    .bind(item_type.id)
    .bind(&title)
    .bind(&input.kind)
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
    insert_outbox(
        &mut tx,
        "item_type",
        item_type.id,
        "DASHBOARD_CHART_ADDED",
        json!({ "chart_id": chart.id, "kind": chart.kind, "config": chart.config, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(chart))
}

/// `PATCH /api/item-types/{slug}/dashboard/charts/{id}`: replace title, kind and config.
pub async fn update_chart(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path((slug, chart_id)): Path<(String, Uuid)>,
    Query(dq): DraftParam,
    Json(input): Json<ChartInput>,
) -> AppResult<Json<DashboardChart>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let schema = Schema::load(&pool, item_type.id).await?;
    let (title, config) = validate_any(&pool, &input, &schema).await?;

    let mut tx = pool.begin().await?;
    let target = Target::TableDashboard(item_type.id);
    let (scope, _) = design::write_scope(&mut tx, policy, &dq, target, &actor).await?;
    fetch_chart(&mut tx, item_type.id, chart_id, scope).await?;
    let chart = sqlx::query_as::<_, DashboardChart>(&format!(
        r#"UPDATE dashboard_charts SET title = $2, kind = $3, config = $4, updated_at = now()
           WHERE id = $1 RETURNING {}"#,
        CHART_COLUMNS
    ))
    .bind(chart_id)
    .bind(&title)
    .bind(&input.kind)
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
    insert_outbox(
        &mut tx,
        "item_type",
        item_type.id,
        "DASHBOARD_CHART_CHANGED",
        json!({ "chart_id": chart.id, "kind": chart.kind, "config": chart.config, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(chart))
}

/// `DELETE /api/item-types/{slug}/dashboard/charts/{id}`
pub async fn delete_chart(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path((slug, chart_id)): Path<(String, Uuid)>,
    Query(dq): DraftParam,
) -> AppResult<Json<Value>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut tx = pool.begin().await?;
    let target = Target::TableDashboard(item_type.id);
    let (scope, _) = design::write_scope(&mut tx, policy, &dq, target, &actor).await?;
    fetch_chart(&mut tx, item_type.id, chart_id, scope).await?;
    sqlx::query("DELETE FROM dashboard_charts WHERE id = $1")
        .bind(chart_id)
        .execute(&mut *tx)
        .await?;
    if let ChartScope::Draft(draft_id) = scope {
        design::touch(&mut tx, draft_id).await?;
        tx.commit().await?;
        return Ok(Json(json!({ "deleted": chart_id })));
    }
    insert_outbox(
        &mut tx,
        "item_type",
        item_type.id,
        "DASHBOARD_CHART_REMOVED",
        json!({ "chart_id": chart_id, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "deleted": chart_id })))
}

#[derive(Debug, Deserialize)]
pub struct ReorderInput {
    pub chart_ids: Vec<Uuid>,
}

/// `PUT /api/item-types/{slug}/dashboard/order` `{ chart_ids }`: the table's
/// charts in their new order; must name each chart exactly once.
pub async fn reorder_charts(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path(slug): Path<String>,
    Query(dq): DraftParam,
    Json(input): Json<ReorderInput>,
) -> AppResult<Json<Value>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut tx = pool.begin().await?;
    let target = Target::TableDashboard(item_type.id);
    let (scope, _) = design::write_scope(&mut tx, policy, &dq, target, &actor).await?;
    let existing: Vec<Uuid> = sqlx::query_scalar(&format!(
        "SELECT id FROM dashboard_charts WHERE {} FOR UPDATE",
        TABLE_CHARTS
    ))
    .bind(item_type.id)
    .bind(scope.draft_id())
    .fetch_all(&mut *tx)
    .await?;
    let given: HashSet<Uuid> = input.chart_ids.iter().copied().collect();
    if given.len() != input.chart_ids.len()
        || given != existing.iter().copied().collect::<HashSet<_>>()
    {
        return Err(AppError::Conflict(
            "The dashboard changed; reload and try again".into(),
        ));
    }
    for (position, id) in input.chart_ids.iter().enumerate() {
        sqlx::query("UPDATE dashboard_charts SET position = $2 WHERE id = $1")
            .bind(id)
            .bind(position as i32)
            .execute(&mut *tx)
            .await?;
    }
    if let ChartScope::Draft(draft_id) = scope {
        design::touch(&mut tx, draft_id).await?;
        tx.commit().await?;
        return Ok(Json(json!({ "chart_ids": input.chart_ids })));
    }
    insert_outbox(
        &mut tx,
        "item_type",
        item_type.id,
        "DASHBOARD_REORDERED",
        json!({ "chart_ids": input.chart_ids, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "chart_ids": input.chart_ids })))
}

/// `POST /api/item-types/{slug}/dashboard/draft`: open (or resume) the acting
/// person's draft of this table's Dashboard tab.
pub async fn open_table_dashboard_draft(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(slug): Path<String>,
) -> AppResult<Json<DraftInfo>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut tx = pool.begin().await?;
    let draft = design::open_draft(&mut tx, Target::TableDashboard(item_type.id), &actor).await?;
    let info = design::draft_info(&mut tx, &draft).await?;
    tx.commit().await?;
    Ok(Json(info))
}
