//! Per-table dashboards. Each table keeps a list of saved charts; the
//! dashboard endpoint returns them with the numbers behind each one, worked
//! out on request over the table's current records (latest revision, not
//! Obsolete) and, for progress charts, its audit trail.
//!
//! Chart kinds and their `config`:
//! - `bar` / `pie`: `{ group_by, measure, value_field }`. `group_by` is a
//!   column key or `lifecycle_state`; `measure` is `count` (default), `sum`
//!   or `avg` of the number column `value_field`.
//! - `line`: `{ series, cumulative }`. `series` is any of `created`,
//!   `submitted`, `released`; one point per day from the first event to today.

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::{
    extract::{Path, Query, State},
    Json,
};
use chrono::{DateTime, Days, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::actor::Actor;
use crate::audit::insert_outbox;
use crate::data_quality::find_violations;
use crate::error::{AppError, AppResult};
use crate::models::FieldDefinition;
use crate::routes::items::hydrate::{get_fields_for_type, get_item_type_by_slug};

pub const LIFECYCLE_KEY: &str = "lifecycle_state";
const MAX_CHARTS: i64 = 24;
/// Progress charts show at most this many days; earlier events form the baseline.
const MAX_DAYS: u64 = 365;
const KINDS: [&str; 3] = ["bar", "pie", "line"];
const SERIES: [(&str, &str); 3] = [
    ("created", "Created"),
    ("submitted", "Submitted for review"),
    ("released", "Released"),
];
const LIFECYCLE_ORDER: [(&str, &str); 4] = [
    ("Draft", "Draft"),
    ("InReview", "In Review"),
    ("Released", "Released"),
    ("Obsolete", "Obsolete"),
];
/// Column types a chart can group by. Lookups are worked out per record when
/// hydrating, so they are left out for now.
const GROUPABLE: [&str; 4] = ["text", "enum", "boolean", "record_link"];
const NUMERIC: [&str; 2] = ["number", "unit_number"];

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
}

const CHART_COLUMNS: &str =
    "id, item_type_id, title, kind, config, position, created_at, updated_at";

#[derive(Debug, Deserialize)]
pub struct ChartInput {
    pub title: String,
    pub kind: String,
    #[serde(default)]
    pub config: Value,
}

#[derive(Debug, Deserialize)]
pub struct DashboardQuery {
    /// IANA time zone for the day buckets of progress charts; UTC if absent or unknown
    pub tz: Option<String>,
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
}

// ---------------------------------------------------------------- Reads

/// `GET /api/item-types/{slug}/dashboard?tz=`
pub async fn get_dashboard(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(query): Query<DashboardQuery>,
) -> AppResult<Json<Dashboard>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let fields = get_fields_for_type(&pool, item_type.id).await?;
    let tz = resolve_tz(&pool, query.tz.as_deref()).await?;

    let records = load_records(&pool, item_type.id).await?;
    let summary = summarize(&pool, item_type.id, &records).await?;

    let charts = sqlx::query_as::<_, DashboardChart>(&format!(
        "SELECT {} FROM dashboard_charts WHERE item_type_id = $1 ORDER BY position, created_at",
        CHART_COLUMNS
    ))
    .bind(item_type.id)
    .fetch_all(&pool)
    .await?;

    let mut out = Vec::with_capacity(charts.len());
    for chart in charts {
        let data = chart_data(&pool, item_type.id, &fields, &records, &chart, &tz).await?;
        out.push(ChartWithData { chart, data });
    }
    Ok(Json(Dashboard {
        summary,
        charts: out,
    }))
}

/// One current record: id, lifecycle state and properties.
struct Record {
    id: Uuid,
    state: String,
    properties: Value,
}

async fn load_records(pool: &PgPool, item_type_id: Uuid) -> AppResult<Vec<Record>> {
    let rows: Vec<(Uuid, String, Value)> = sqlx::query_as(
        r#"SELECT id, lifecycle_state, properties FROM items
           WHERE item_type_id = $1 AND is_latest AND lifecycle_state <> 'Obsolete'"#,
    )
    .bind(item_type_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, state, properties)| Record {
            id,
            state,
            properties,
        })
        .collect())
}

async fn summarize(
    pool: &PgPool,
    item_type_id: Uuid,
    records: &[Record],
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

async fn chart_data(
    pool: &PgPool,
    item_type_id: Uuid,
    fields: &[FieldDefinition],
    records: &[Record],
    chart: &DashboardChart,
    tz: &str,
) -> AppResult<Value> {
    if chart.kind == "line" {
        let series: Vec<String> = chart.config["series"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let cumulative = chart.config["cumulative"].as_bool().unwrap_or(true);
        return progress_data(pool, item_type_id, &series, cumulative, tz).await;
    }
    let group_by = chart.config["group_by"].as_str().unwrap_or_default();
    let measure = chart.config["measure"].as_str().unwrap_or("count");
    let value_field = match chart.config["value_field"].as_str() {
        Some(key) if measure != "count" => match fields.iter().find(|f| f.key == key) {
            Some(f) => Some(f),
            None => return Ok(problem("The number column this chart adds up was removed.")),
        },
        _ => None,
    };
    let grouping = match grouping(pool, fields, records, group_by).await? {
        Ok(g) => g,
        Err(message) => return Ok(problem(message)),
    };
    Ok(grouped(records, value_field, measure, &grouping))
}

/// How a column splits records into buckets.
struct Grouping {
    /// Each record's bucket keys, by record id; None is the blank bucket.
    /// A record with several links has several keys.
    keys: HashMap<Uuid, Vec<Option<String>>>,
    /// Bucket order for enum options, lifecycle states and yes/no
    order: Option<Vec<String>>,
    labels: Labels,
}

enum Labels {
    Plain,
    Lifecycle,
    YesNo,
}

impl Labels {
    fn label(&self, key: &str) -> String {
        match self {
            Labels::Plain => key.to_string(),
            Labels::Lifecycle => LIFECYCLE_ORDER
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, label)| label.to_string())
                .unwrap_or_else(|| key.to_string()),
            Labels::YesNo => if key == "true" { "Yes" } else { "No" }.to_string(),
        }
    }
}

/// The buckets of `group_by` for these records, or a message when the column is gone.
async fn grouping(
    pool: &PgPool,
    fields: &[FieldDefinition],
    records: &[Record],
    group_by: &str,
) -> AppResult<Result<Grouping, &'static str>> {
    let each = |f: &dyn Fn(&Record) -> Option<String>| -> HashMap<Uuid, Vec<Option<String>>> {
        records.iter().map(|r| (r.id, vec![f(r)])).collect()
    };
    if group_by == LIFECYCLE_KEY {
        return Ok(Ok(Grouping {
            keys: each(&|r| Some(r.state.clone())),
            order: Some(LIFECYCLE_ORDER.iter().map(|(k, _)| k.to_string()).collect()),
            labels: Labels::Lifecycle,
        }));
    }
    let Some(field) = fields.iter().find(|f| f.key == group_by) else {
        return Ok(Err("The column this chart groups by was removed."));
    };
    let key = field.key.as_str();
    Ok(Ok(match field.data_type.as_str() {
        "record_link" => {
            let ids: Vec<Uuid> = records.iter().map(|r| r.id).collect();
            let rows: Vec<(Uuid, String)> = sqlx::query_as(
                r#"SELECT l.source_item_id, t.item_code FROM item_links l
                   JOIN items t ON t.id = l.target_item_id
                   WHERE l.source_item_id = ANY($1) AND l.source_field_key = $2
                   ORDER BY l.position"#,
            )
            .bind(&ids)
            .bind(key)
            .fetch_all(pool)
            .await?;
            let mut keys: HashMap<Uuid, Vec<Option<String>>> =
                records.iter().map(|r| (r.id, Vec::new())).collect();
            for (source, code) in rows {
                keys.entry(source).or_default().push(Some(code));
            }
            for k in keys.values_mut() {
                if k.is_empty() {
                    k.push(None);
                }
            }
            Grouping {
                keys,
                order: None,
                labels: Labels::Plain,
            }
        }
        "boolean" => Grouping {
            keys: each(&|r| r.properties[key].as_bool().map(|b| b.to_string())),
            order: Some(vec!["true".into(), "false".into()]),
            labels: Labels::YesNo,
        },
        data_type => Grouping {
            keys: each(&|r| text_value(&r.properties[key])),
            order: (data_type == "enum").then(|| {
                field.config["options"]
                    .as_array()
                    .map(|o| {
                        o.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default()
            }),
            labels: Labels::Plain,
        },
    }))
}

fn problem(message: &str) -> Value {
    json!({ "problem": message })
}

/// A cell as a bucket key: trimmed text, or a number/bool as text; blank is None.
fn text_value(v: &Value) -> Option<String> {
    let s = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    (!s.is_empty()).then_some(s)
}

/// A number or unit_number cell as f64.
fn number_value(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Object(o) => o.get("value").and_then(Value::as_f64),
        _ => None,
    }
}

/// Count (or sum / average `value_field`) per bucket. A record with
/// several keys (a multi-record link) counts under each.
/// Buckets follow `order` when given (enum options, lifecycle), else largest
/// first; blanks come last.
fn grouped(
    records: &[Record],
    value_field: Option<&FieldDefinition>,
    measure: &str,
    grouping: &Grouping,
) -> Value {
    let order = &grouping.order;
    // key -> (records, sum of values, records with a value)
    let mut acc: BTreeMap<Option<String>, (u64, f64, u64)> = BTreeMap::new();
    for record in records {
        let value = value_field.and_then(|f| number_value(&record.properties[&f.key]));
        for key in grouping.keys.get(&record.id).into_iter().flatten() {
            let entry = acc.entry(key.clone()).or_default();
            entry.0 += 1;
            if let Some(v) = value {
                entry.1 += v;
                entry.2 += 1;
            }
        }
    }
    let mut buckets: Vec<(Option<String>, u64, Option<f64>)> = acc
        .into_iter()
        .filter_map(|(key, (count, sum, with_value))| {
            let value = match measure {
                "sum" => Some(sum),
                "avg" if with_value > 0 => Some(sum / with_value as f64),
                "avg" => None,
                _ => Some(count as f64),
            }?;
            Some((key, count, Some((value * 100.0).round() / 100.0)))
        })
        .collect();
    let rank = |key: &Option<String>| -> usize {
        match (key, order) {
            (None, _) => usize::MAX,
            (Some(k), Some(order)) => order.iter().position(|o| o == k).unwrap_or(order.len()),
            _ => 0,
        }
    };
    buckets.sort_by(|a, b| {
        rank(&a.0).cmp(&rank(&b.0)).then_with(|| {
            if order.is_some() {
                a.0.cmp(&b.0)
            } else {
                b.2.partial_cmp(&a.2)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.0.cmp(&b.0))
            }
        })
    });
    let unit = value_field.and_then(|f| f.config["unit"].as_str().map(String::from));
    json!({
        "measure": measure,
        "value_field": value_field.map(|f| f.name.clone()),
        "unit": unit,
        "records": records.len(),
        "buckets": buckets.into_iter().map(|(key, count, value)| json!({
            "key": key,
            "label": key.as_deref().map(|k| grouping.labels.label(k)).unwrap_or_else(|| "(blank)".into()),
            "count": count,
            "value": value,
        })).collect::<Vec<_>>(),
    })
}

/// Daily counts of created / submitted / released records, from the audit log.
async fn progress_data(
    pool: &PgPool,
    item_type_id: Uuid,
    series: &[String],
    cumulative: bool,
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
           ) e
           WHERE s IS NOT NULL
           GROUP BY d, s"#,
    )
    .bind(item_type_id)
    .bind(tz)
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
    /// The bucket's key; absent for the blank bucket
    pub key: Option<String>,
}

/// `GET /api/item-types/{slug}/dashboard/records?group_by=&key=`: ids of the
/// current records in one bar or slice (the blank bucket when `key` is absent).
pub async fn bucket_records(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(query): Query<BucketQuery>,
) -> AppResult<Json<Vec<Uuid>>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let fields = get_fields_for_type(&pool, item_type.id).await?;
    let records = load_records(&pool, item_type.id).await?;
    let grouping = grouping(&pool, &fields, &records, &query.group_by)
        .await?
        .map_err(|message| AppError::field("group_by", message))?;
    let wanted = query.key.filter(|k| !k.is_empty());
    Ok(Json(
        records
            .iter()
            .filter(|r| {
                grouping
                    .keys
                    .get(&r.id)
                    .is_some_and(|keys| keys.contains(&wanted))
            })
            .map(|r| r.id)
            .collect(),
    ))
}

// ---------------------------------------------------------------- Writes

/// Check a chart against the table's columns; returns the normalized config.
fn validate_chart(input: &ChartInput, fields: &[FieldDefinition]) -> AppResult<(String, Value)> {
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
    if !KINDS.contains(&input.kind.as_str()) {
        return Err(AppError::field(
            "kind",
            "Chart type must be bar, pie or line",
        ));
    }
    let config = &input.config;
    if input.kind == "line" {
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

    let group_by = config["group_by"].as_str().unwrap_or_default();
    if group_by != LIFECYCLE_KEY {
        match fields.iter().find(|f| f.key == group_by) {
            None => return Err(AppError::field("group_by", "Pick a column to group by")),
            Some(f) if !GROUPABLE.contains(&f.data_type.as_str()) => {
                return Err(AppError::field(
                    "group_by",
                    format!(
                        "'{}' can't be grouped: pick a text, choice, yes/no or link column",
                        f.name
                    ),
                ))
            }
            _ => {}
        }
    }
    let measure = config["measure"].as_str().unwrap_or("count");
    if input.kind == "pie" && measure == "avg" {
        return Err(AppError::field(
            "measure",
            "A pie shows parts of a whole: use a bar chart for averages",
        ));
    }
    match measure {
        "count" => Ok((title, json!({ "group_by": group_by, "measure": "count" }))),
        "sum" | "avg" => {
            let value_field = config["value_field"].as_str().unwrap_or_default();
            match fields.iter().find(|f| f.key == value_field) {
                Some(f) if NUMERIC.contains(&f.data_type.as_str()) => Ok((
                    title,
                    json!({ "group_by": group_by, "measure": measure, "value_field": value_field }),
                )),
                _ => Err(AppError::field(
                    "value_field",
                    "Pick a number column to add up or average",
                )),
            }
        }
        _ => Err(AppError::field(
            "measure",
            "Measure must be count, sum or avg",
        )),
    }
}

async fn fetch_chart(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    chart_id: Uuid,
) -> AppResult<DashboardChart> {
    sqlx::query_as::<_, DashboardChart>(&format!(
        "SELECT {} FROM dashboard_charts WHERE id = $1 AND item_type_id = $2 FOR UPDATE",
        CHART_COLUMNS
    ))
    .bind(chart_id)
    .bind(item_type_id)
    .fetch_optional(conn)
    .await?
    .ok_or_else(|| AppError::NotFound("Chart not found".into()))
}

/// `POST /api/item-types/{slug}/dashboard/charts`
pub async fn create_chart(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(slug): Path<String>,
    Json(input): Json<ChartInput>,
) -> AppResult<Json<DashboardChart>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let fields = get_fields_for_type(&pool, item_type.id).await?;
    let (title, config) = validate_chart(&input, &fields)?;

    let mut tx = pool.begin().await?;
    // Lock the table's row so two adds don't take the same position
    sqlx::query("SELECT id FROM item_types WHERE id = $1 FOR UPDATE")
        .bind(item_type.id)
        .execute(&mut *tx)
        .await?;
    let (count, next): (i64, i32) = sqlx::query_as(
        "SELECT count(*), COALESCE(max(position) + 1, 0) FROM dashboard_charts WHERE item_type_id = $1",
    )
    .bind(item_type.id)
    .fetch_one(&mut *tx)
    .await?;
    if count >= MAX_CHARTS {
        return Err(AppError::Conflict(format!(
            "A dashboard holds at most {} charts",
            MAX_CHARTS
        )));
    }
    let chart = sqlx::query_as::<_, DashboardChart>(&format!(
        r#"INSERT INTO dashboard_charts (id, item_type_id, title, kind, config, position, created_by_id)
           VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING {}"#,
        CHART_COLUMNS
    ))
    .bind(Uuid::now_v7())
    .bind(item_type.id)
    .bind(&title)
    .bind(&input.kind)
    .bind(&config)
    .bind(next)
    .bind(actor.id)
    .fetch_one(&mut *tx)
    .await?;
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
    actor: Actor,
    Path((slug, chart_id)): Path<(String, Uuid)>,
    Json(input): Json<ChartInput>,
) -> AppResult<Json<DashboardChart>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let fields = get_fields_for_type(&pool, item_type.id).await?;
    let (title, config) = validate_chart(&input, &fields)?;

    let mut tx = pool.begin().await?;
    fetch_chart(&mut tx, item_type.id, chart_id).await?;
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
    actor: Actor,
    Path((slug, chart_id)): Path<(String, Uuid)>,
) -> AppResult<Json<Value>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut tx = pool.begin().await?;
    fetch_chart(&mut tx, item_type.id, chart_id).await?;
    sqlx::query("DELETE FROM dashboard_charts WHERE id = $1")
        .bind(chart_id)
        .execute(&mut *tx)
        .await?;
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
    actor: Actor,
    Path(slug): Path<String>,
    Json(input): Json<ReorderInput>,
) -> AppResult<Json<Value>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut tx = pool.begin().await?;
    let existing: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM dashboard_charts WHERE item_type_id = $1 FOR UPDATE")
            .bind(item_type.id)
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
