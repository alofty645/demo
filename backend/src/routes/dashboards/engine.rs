//! The numbers behind dashboard charts, worked out on request over a table's
//! current records (latest revision, not Obsolete).
//!
//! A chart names columns by key. [`describe`] checks a key against the table
//! and says what kind of column it is; [`load`] reads that column's values for
//! every record; [`Dimension`] turns values into bucket keys (dates by day,
//! week, month, quarter or year); [`Filter`]s narrow the records; and the
//! `grouped` / `scatter` / `kpi` functions build the data each chart draws.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::{Datelike, Days, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::dates::{format_date, parse_date};
use crate::error::AppResult;
use crate::models::{FieldDefinition, ItemType};

pub const LIFECYCLE_KEY: &str = "lifecycle_state";
pub const LIFECYCLE_ORDER: [(&str, &str); 4] = [
    ("Draft", "Draft"),
    ("InReview", "In Review"),
    ("Released", "Released"),
    ("Obsolete", "Obsolete"),
];
/// Date dimensions fill every step between the first and last date; more
/// steps than this asks for a larger step instead.
const MAX_DATE_BUCKETS: usize = 400;
/// Split series beyond this many fold into "Other" (one colour per series).
const MAX_SERIES: usize = 8;
/// Scatter charts draw at most this many points.
const MAX_POINTS: usize = 2000;
pub const OTHER_KEY: &str = "__other__";

/// One current record.
pub struct Record {
    pub id: Uuid,
    pub code: String,
    pub label: String,
    pub state: String,
    pub properties: Value,
}

pub async fn load_records(
    pool: &PgPool,
    item_type: &ItemType,
    fields: &[FieldDefinition],
) -> AppResult<Vec<Record>> {
    let rows: Vec<(Uuid, String, String, Value)> = sqlx::query_as(
        r#"SELECT id, item_code, lifecycle_state, properties FROM items
           WHERE item_type_id = $1 AND is_latest AND lifecycle_state <> 'Obsolete'
           ORDER BY item_code"#,
    )
    .bind(item_type.id)
    .fetch_all(pool)
    .await?;
    let label_key = item_type.label_field_key.clone().or_else(|| {
        fields
            .iter()
            .find(|f| f.data_type == "text")
            .map(|f| f.key.clone())
    });
    Ok(rows
        .into_iter()
        .map(|(id, code, state, properties)| {
            let label = label_key
                .as_ref()
                .and_then(|k| properties[k].as_str())
                .filter(|s| !s.trim().is_empty())
                .map(String::from)
                .unwrap_or_else(|| code.clone());
            Record {
                id,
                code,
                label,
                state,
                properties,
            }
        })
        .collect())
}

// ---------------------------------------------------------------- Columns

/// What a column holds, as far as charts care.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Text,
    /// A choice column, with its options in order
    Choice(Vec<String>),
    YesNo,
    /// Linked records; values are the targets' IDs
    Link,
    Lifecycle,
    Number,
    Date,
}

impl Kind {
    /// Columns whose values make buckets (numbers don't, yet).
    pub fn groupable(&self) -> bool {
        !matches!(self, Kind::Number)
    }
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Choice(_) => "choice",
            Kind::YesNo => "yes/no",
            Kind::Link => "link",
            Kind::Lifecycle => "lifecycle",
            Kind::Number => "number",
            Kind::Date => "date",
        }
    }
}

/// Every table's columns, so chart columns can follow links into other tables.
pub struct Schema {
    pub table: Uuid,
    fields: HashMap<Uuid, Vec<FieldDefinition>>,
}

impl Schema {
    pub async fn load(pool: &PgPool, table: Uuid) -> AppResult<Schema> {
        let rows: Vec<FieldDefinition> = sqlx::query_as(&format!(
            "SELECT {} FROM field_definitions ORDER BY display_order, name",
            crate::models::FIELD_COLUMNS
        ))
        .fetch_all(pool)
        .await?;
        let mut fields: HashMap<Uuid, Vec<FieldDefinition>> = HashMap::new();
        for f in rows {
            fields.entry(f.item_type_id).or_default().push(f);
        }
        Ok(Schema { table, fields })
    }

    /// The chart's own table's columns.
    pub fn fields(&self) -> &[FieldDefinition] {
        self.fields_of(self.table)
    }

    fn fields_of(&self, table: Uuid) -> &[FieldDefinition] {
        self.fields.get(&table).map(Vec::as_slice).unwrap_or(&[])
    }
}

/// A path can follow at most this many links (`supplier.country` is one).
const MAX_HOPS: usize = 3;
/// Separates a link column from a column of the linked table in a key.
pub const PATH_SEP: char = '.';

/// Where a column's values come from.
#[derive(Debug, Clone)]
enum Source {
    Lifecycle,
    Property(String),
    Link(String),
    /// A calculated column, with its table's columns for the formula
    Formula(Box<FieldDefinition>, Arc<Vec<FieldDefinition>>),
    /// Follow a link column, then read a column of the linked records
    Path(String, Box<ColumnInfo>),
}

/// A checked column reference.
#[derive(Debug, Clone)]
pub struct ColumnInfo {
    pub key: String,
    pub name: String,
    pub kind: Kind,
    pub unit: Option<String>,
    source: Source,
}

/// A column's values for each record: an empty list is blank; a link column
/// holding several records has several values.
pub struct Column {
    pub info: ColumnInfo,
    values: HashMap<Uuid, Vec<Value>>,
}

impl Column {
    pub fn values(&self, id: Uuid) -> &[Value] {
        self.values.get(&id).map(Vec::as_slice).unwrap_or(&[])
    }
    pub fn number(&self, id: Uuid) -> Option<f64> {
        self.values(id).iter().find_map(Value::as_f64)
    }
    pub fn date(&self, id: Uuid) -> Option<NaiveDate> {
        self.values(id)
            .iter()
            .find_map(|v| v.as_str().and_then(parse_date))
    }
}

const REMOVED: &str = "A column this chart uses was removed.";

/// Check `key` against the table: its column, or a message for the chart.
/// `link.column` reads a column of the linked records (up to three links deep).
pub fn describe(schema: &Schema, key: &str) -> Result<ColumnInfo, String> {
    let mut info = describe_in(schema, schema.table, key, 0)?;
    info.key = key.to_string();
    Ok(info)
}

fn describe_in(schema: &Schema, table: Uuid, key: &str, hops: usize) -> Result<ColumnInfo, String> {
    let fields = schema.fields_of(table);
    if let Some((link_key, rest)) = key.split_once(PATH_SEP) {
        if hops >= MAX_HOPS {
            return Err(format!("Follow at most {} links", MAX_HOPS));
        }
        let link = fields
            .iter()
            .find(|f| f.key == link_key && f.data_type == "record_link")
            .ok_or(REMOVED)?;
        return follow(schema, link, rest, &link.name, hops);
    }
    if key == LIFECYCLE_KEY {
        return Ok(ColumnInfo {
            key: key.into(),
            name: "Lifecycle state".into(),
            kind: Kind::Lifecycle,
            unit: None,
            source: Source::Lifecycle,
        });
    }
    let field = fields.iter().find(|f| f.key == key).ok_or(REMOVED)?;
    let kind = match field.data_type.as_str() {
        "text" => Kind::Text,
        "enum" => Kind::Choice(
            field.config["options"]
                .as_array()
                .map(|o| {
                    o.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
        ),
        "boolean" => Kind::YesNo,
        "record_link" => Kind::Link,
        "number" | "unit_number" | "formula" => Kind::Number,
        "date" => Kind::Date,
        "lookup" => {
            // A lookup is a link path someone saved as a column
            let link_key = field.config["link_field_key"].as_str().unwrap_or_default();
            let target_key = field.config["target_field_key"]
                .as_str()
                .unwrap_or_default();
            let link = fields
                .iter()
                .find(|f| f.key == link_key && f.data_type == "record_link")
                .ok_or(REMOVED)?;
            let mut info = follow(schema, link, target_key, &link.name, hops)?;
            info.key = key.into();
            info.name = field.name.clone();
            return Ok(info);
        }
        _ => return Err(format!("'{}' can't be charted yet.", field.name)),
    };
    let source = match field.data_type.as_str() {
        "record_link" => Source::Link(field.key.clone()),
        "formula" => Source::Formula(Box::new(field.clone()), Arc::new(fields.to_vec())),
        _ => Source::Property(field.key.clone()),
    };
    Ok(ColumnInfo {
        key: key.into(),
        name: field.name.clone(),
        kind,
        unit: field.config["unit"].as_str().map(String::from),
        source,
    })
}

/// A column of the records `link` points at.
fn follow(
    schema: &Schema,
    link: &FieldDefinition,
    rest: &str,
    link_name: &str,
    hops: usize,
) -> Result<ColumnInfo, String> {
    let target = link.config["target_item_type_id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or(REMOVED)?;
    let inner = describe_in(schema, target, rest, hops + 1)?;
    Ok(ColumnInfo {
        key: format!("{}{}{}", link.key, PATH_SEP, rest),
        name: format!("{} › {}", link_name, inner.name),
        kind: inner.kind.clone(),
        unit: inner.unit.clone(),
        source: Source::Path(link.key.clone(), Box::new(inner)),
    })
}

type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Read a column's values for these records.
pub fn load<'a>(
    pool: &'a PgPool,
    info: &'a ColumnInfo,
    records: &'a [Record],
) -> BoxFuture<'a, AppResult<Column>> {
    Box::pin(async move {
        let mut values: HashMap<Uuid, Vec<Value>> = HashMap::with_capacity(records.len());
        let ids: Vec<Uuid> = records.iter().map(|r| r.id).collect();
        match &info.source {
            Source::Lifecycle => {
                for r in records {
                    values.insert(r.id, vec![Value::String(r.state.clone())]);
                }
            }
            Source::Property(key) => {
                for r in records {
                    if let Some(v) = cell(&r.properties[key], &info.kind) {
                        values.insert(r.id, vec![v]);
                    }
                }
            }
            Source::Formula(field, fields) => {
                for r in records {
                    if let Some(v) = crate::formula::value(field, fields, &r.properties) {
                        values.insert(r.id, vec![Value::from(v)]);
                    }
                }
            }
            Source::Link(key) => {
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
                for (source, code) in rows {
                    values.entry(source).or_default().push(Value::String(code));
                }
            }
            Source::Path(key, inner) => {
                // The linked revisions themselves, as pinned or tracked by each link
                let rows: Vec<(Uuid, Uuid, String, String, Value)> = sqlx::query_as(
                    r#"SELECT l.source_item_id, t.id, t.item_code, t.lifecycle_state, t.properties
                       FROM item_links l JOIN items t ON t.id = l.target_item_id
                       WHERE l.source_item_id = ANY($1) AND l.source_field_key = $2
                       ORDER BY l.position"#,
                )
                .bind(&ids)
                .bind(key)
                .fetch_all(pool)
                .await?;
                let mut seen = HashSet::new();
                let mut targets = Vec::new();
                for (_, id, code, state, properties) in &rows {
                    if seen.insert(*id) {
                        targets.push(Record {
                            id: *id,
                            code: code.clone(),
                            label: code.clone(),
                            state: state.clone(),
                            properties: properties.clone(),
                        });
                    }
                }
                let column = load(pool, inner, &targets).await?;
                for (source, target, ..) in &rows {
                    let entry = values.entry(*source).or_default();
                    for v in column.values(*target) {
                        if !entry.contains(v) {
                            entry.push(v.clone());
                        }
                    }
                }
            }
        }
        Ok(Column {
            info: info.clone(),
            values,
        })
    })
}

/// A stored value as the column kind reads it; blank is None.
fn cell(v: &Value, kind: &Kind) -> Option<Value> {
    match kind {
        Kind::Number => match v {
            Value::Number(_) => Some(v.clone()),
            Value::Object(o) => o.get("value").filter(|n| n.is_number()).cloned(),
            _ => None,
        },
        Kind::YesNo => v.as_bool().map(Value::Bool),
        Kind::Date => v
            .as_str()
            .and_then(parse_date)
            .map(|d| Value::String(format_date(d))),
        _ => {
            let s = match v {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => return None,
            };
            (!s.is_empty()).then_some(Value::String(s))
        }
    }
}

// ---------------------------------------------------------------- Dimensions

/// Steps for grouping dates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DateStep {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl DateStep {
    pub fn parse(s: Option<&str>) -> Result<DateStep, String> {
        match s.unwrap_or("month") {
            "day" => Ok(DateStep::Day),
            "week" => Ok(DateStep::Week),
            "month" => Ok(DateStep::Month),
            "quarter" => Ok(DateStep::Quarter),
            "year" => Ok(DateStep::Year),
            other => Err(format!(
                "Unknown date step '{}': use day, week, month, quarter or year",
                other
            )),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            DateStep::Day => "day",
            DateStep::Week => "week",
            DateStep::Month => "month",
            DateStep::Quarter => "quarter",
            DateStep::Year => "year",
        }
    }
    /// First day of the step holding `d`.
    fn start(self, d: NaiveDate) -> NaiveDate {
        match self {
            DateStep::Day => d,
            DateStep::Week => d - Days::new(d.weekday().num_days_from_monday() as u64),
            DateStep::Month => d.with_day(1).unwrap(),
            DateStep::Quarter => {
                NaiveDate::from_ymd_opt(d.year(), (d.month0() / 3) * 3 + 1, 1).unwrap()
            }
            DateStep::Year => NaiveDate::from_ymd_opt(d.year(), 1, 1).unwrap(),
        }
    }
    fn next(self, start: NaiveDate) -> NaiveDate {
        match self {
            DateStep::Day => start + Days::new(1),
            DateStep::Week => start + Days::new(7),
            DateStep::Month => start.checked_add_months(chrono::Months::new(1)).unwrap(),
            DateStep::Quarter => start.checked_add_months(chrono::Months::new(3)).unwrap(),
            DateStep::Year => start.checked_add_months(chrono::Months::new(12)).unwrap(),
        }
    }
    /// The bucket key: the step's first day, so keys sort and parse as dates.
    fn key(self, d: NaiveDate) -> String {
        format_date(self.start(d))
    }
    fn label(self, start: NaiveDate) -> String {
        match self {
            DateStep::Day => start.format("%-d %b %Y").to_string(),
            DateStep::Week => format!("Week of {}", start.format("%-d %b %Y")),
            DateStep::Month => start.format("%b %Y").to_string(),
            DateStep::Quarter => format!("Q{} {}", start.month0() / 3 + 1, start.year()),
            DateStep::Year => start.year().to_string(),
        }
    }
    /// Last day of the step starting at `start`.
    pub fn end(self, start: NaiveDate) -> NaiveDate {
        self.next(start) - Days::new(1)
    }
}

/// A column that splits records into buckets.
pub struct Dimension {
    pub column: Arc<Column>,
    pub step: Option<DateStep>,
}

impl Dimension {
    pub fn new(column: Arc<Column>, step: Option<DateStep>) -> Dimension {
        let step = (column.info.kind == Kind::Date).then(|| step.unwrap_or(DateStep::Month));
        Dimension { column, step }
    }

    pub fn is_date(&self) -> bool {
        self.step.is_some()
    }

    /// A record's bucket keys; `[None]` is the blank bucket.
    pub fn keys(&self, id: Uuid) -> Vec<Option<String>> {
        let values = self.column.values(id);
        let mut keys: Vec<Option<String>> = Vec::with_capacity(values.len());
        for k in values.iter().filter_map(|v| self.key_of(v)).map(Some) {
            // Two linked records with the same value count once under it
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        if keys.is_empty() {
            vec![None]
        } else {
            keys
        }
    }

    fn key_of(&self, v: &Value) -> Option<String> {
        if let Some(step) = self.step {
            return v.as_str().and_then(parse_date).map(|d| step.key(d));
        }
        match v {
            Value::String(s) => Some(s.clone()),
            Value::Bool(b) => Some(b.to_string()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }

    pub fn label(&self, key: &str) -> String {
        if key == OTHER_KEY {
            return "Other".into();
        }
        if let Some(step) = self.step {
            return parse_date(key)
                .map(|d| step.label(d))
                .unwrap_or_else(|| key.into());
        }
        match self.column.info.kind {
            Kind::Lifecycle => LIFECYCLE_ORDER
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, label)| label.to_string())
                .unwrap_or_else(|| key.to_string()),
            Kind::YesNo => if key == "true" { "Yes" } else { "No" }.to_string(),
            _ => key.to_string(),
        }
    }

    /// A fixed bucket order (choice options, lifecycle, yes/no), if any.
    fn fixed_order(&self) -> Option<Vec<String>> {
        match &self.column.info.kind {
            Kind::Choice(options) => Some(options.clone()),
            Kind::Lifecycle => Some(LIFECYCLE_ORDER.iter().map(|(k, _)| k.to_string()).collect()),
            Kind::YesNo => Some(vec!["true".into(), "false".into()]),
            _ => None,
        }
    }

    /// Order bucket keys: dates in time order with every step between the
    /// first and last filled in; fixed orders as given; others by `size`,
    /// largest first. Blank comes last.
    fn order(
        &self,
        mut keys: Vec<Option<String>>,
        size: impl Fn(&Option<String>) -> f64,
    ) -> Result<Vec<Option<String>>, String> {
        let has_blank = keys.iter().any(Option::is_none);
        keys.retain(Option::is_some);
        if let Some(step) = self.step {
            let dates: Vec<NaiveDate> = keys
                .iter()
                .filter_map(|k| k.as_deref().and_then(parse_date))
                .collect();
            let mut out = Vec::new();
            if let (Some(first), Some(last)) = (dates.iter().min(), dates.iter().max()) {
                let mut d = *first;
                while d <= *last {
                    if out.len() >= MAX_DATE_BUCKETS {
                        return Err(format!(
                            "Too many {}s to show: pick a longer step or filter the dates.",
                            step.as_str()
                        ));
                    }
                    out.push(Some(format_date(d)));
                    d = step.next(d);
                }
            }
            if has_blank {
                out.push(None);
            }
            return Ok(out);
        }
        match self.fixed_order() {
            Some(order) => {
                let rank = |k: &Option<String>| {
                    k.as_ref()
                        .and_then(|k| order.iter().position(|o| o == k))
                        .unwrap_or(order.len())
                };
                keys.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
            }
            None => keys.sort_by(|a, b| {
                size(b)
                    .partial_cmp(&size(a))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.cmp(b))
            }),
        }
        if has_blank {
            keys.push(None);
        }
        Ok(keys)
    }

    /// Does any of the record's keys fall in `keys`?
    pub fn matches(&self, id: Uuid, keys: &[Option<String>]) -> bool {
        self.keys(id).iter().any(|k| keys.contains(k))
    }
}

// ---------------------------------------------------------------- Filters

/// Narrows the records a chart counts. `values` keeps records with any of
/// those bucket keys (null is blank; dates use `step` keys); `min`/`max`
/// keep numbers or dates in that range, both ends included.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Filter {
    pub column: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<DateStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<Value>,
}

/// Parse filters given as JSON (chart config or query string).
pub fn parse_filters(v: &Value) -> Result<Vec<Filter>, String> {
    if v.is_null() {
        return Ok(Vec::new());
    }
    let filters: Vec<Filter> =
        serde_json::from_value(v.clone()).map_err(|_| "Filters aren't in the right shape")?;
    if filters.len() > 20 {
        return Err("Use at most 20 filters".into());
    }
    Ok(filters)
}

/// Check filters against the table; returns them tidied.
pub fn check_filters(schema: &Schema, filters: &[Filter]) -> Result<Vec<Filter>, String> {
    filters
        .iter()
        .map(|f| {
            let info = describe(schema, &f.column)?;
            let mut f = f.clone();
            let ranged = f.min.is_some() || f.max.is_some();
            if f.values.is_none() && !ranged {
                return Err(format!("Pick what to keep for '{}'", info.name));
            }
            if ranged {
                for bound in [&mut f.min, &mut f.max].into_iter().flatten() {
                    *bound = match info.kind {
                        Kind::Number => bound
                            .as_f64()
                            .map(Value::from)
                            .ok_or_else(|| format!("'{}' filter needs numbers", info.name))?,
                        Kind::Date => bound
                            .as_str()
                            .and_then(parse_date)
                            .map(|d| Value::String(format_date(d)))
                            .ok_or_else(|| format!("'{}' filter needs dates", info.name))?,
                        _ => return Err(format!("'{}' can't be filtered by a range", info.name)),
                    };
                }
            }
            if f.values.is_some() && info.kind == Kind::Number {
                return Err(format!("Filter '{}' by a range of numbers", info.name));
            }
            f.step = (info.kind == Kind::Date && f.values.is_some())
                .then(|| f.step.unwrap_or(DateStep::Day));
            Ok(f)
        })
        .collect()
}

/// Columns the filters and the chart use, loaded once.
pub struct Columns<'a> {
    pool: &'a PgPool,
    schema: &'a Schema,
    records: &'a [Record],
    loaded: HashMap<String, Arc<Column>>,
}

impl<'a> Columns<'a> {
    pub fn pool(&self) -> &'a PgPool {
        self.pool
    }

    pub fn new(pool: &'a PgPool, schema: &'a Schema, records: &'a [Record]) -> Columns<'a> {
        Columns {
            pool,
            schema,
            records,
            loaded: HashMap::new(),
        }
    }

    /// The column for `key`, or a message for the chart.
    pub async fn get(&mut self, key: &str) -> AppResult<Result<Arc<Column>, String>> {
        if let Some(c) = self.loaded.get(key) {
            return Ok(Ok(c.clone()));
        }
        let info = match describe(self.schema, key) {
            Ok(info) => info,
            Err(message) => return Ok(Err(message)),
        };
        let column = Arc::new(load(self.pool, &info, self.records).await?);
        self.loaded.insert(key.to_string(), column.clone());
        Ok(Ok(column))
    }

    pub async fn dimension(
        &mut self,
        key: &str,
        step: Option<DateStep>,
    ) -> AppResult<Result<Dimension, String>> {
        Ok(self.get(key).await?.map(|c| Dimension::new(c, step)))
    }

    /// The records passing every filter.
    pub async fn filter(
        &mut self,
        filters: &[Filter],
    ) -> AppResult<Result<Vec<&'a Record>, String>> {
        let mut keep: Vec<&'a Record> = self.records.iter().collect();
        for f in filters {
            let column = match self.get(&f.column).await? {
                Ok(c) => c,
                Err(m) => return Ok(Err(m)),
            };
            if let Some(values) = &f.values {
                let dim = Dimension::new(column.clone(), f.step);
                keep.retain(|r| dim.matches(r.id, values));
            }
            if f.min.is_some() || f.max.is_some() {
                keep.retain(|r| in_range(&column, r.id, f));
            }
        }
        Ok(Ok(keep))
    }
}

fn in_range(column: &Column, id: Uuid, f: &Filter) -> bool {
    if column.info.kind == Kind::Date {
        let Some(d) = column.date(id) else {
            return false;
        };
        let bound = |b: &Option<Value>| b.as_ref().and_then(|v| v.as_str()).and_then(parse_date);
        bound(&f.min).is_none_or(|m| d >= m) && bound(&f.max).is_none_or(|m| d <= m)
    } else {
        let Some(n) = column.number(id) else {
            return false;
        };
        f.min
            .as_ref()
            .and_then(Value::as_f64)
            .is_none_or(|m| n >= m)
            && f.max
                .as_ref()
                .and_then(Value::as_f64)
                .is_none_or(|m| n <= m)
    }
}

// ---------------------------------------------------------------- Measures

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Measure {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

impl Measure {
    pub fn parse(s: Option<&str>) -> Result<Measure, String> {
        match s.unwrap_or("count") {
            "count" => Ok(Measure::Count),
            "sum" => Ok(Measure::Sum),
            "avg" => Ok(Measure::Avg),
            "min" => Ok(Measure::Min),
            "max" => Ok(Measure::Max),
            _ => Err("Measure must be count, sum, avg, min or max".into()),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Measure::Count => "count",
            Measure::Sum => "sum",
            Measure::Avg => "avg",
            Measure::Min => "min",
            Measure::Max => "max",
        }
    }
}

/// Running totals for one bucket; they merge, so "Other" stays exact.
#[derive(Debug, Clone, Copy, Default)]
struct Stats {
    count: u64,
    sum: f64,
    n: u64,
    min: Option<f64>,
    max: Option<f64>,
}

impl Stats {
    fn add(&mut self, value: Option<f64>) {
        self.count += 1;
        if let Some(v) = value {
            self.sum += v;
            self.n += 1;
            self.min = Some(self.min.map_or(v, |m| m.min(v)));
            self.max = Some(self.max.map_or(v, |m| m.max(v)));
        }
    }
    fn merge(&mut self, o: &Stats) {
        self.count += o.count;
        self.sum += o.sum;
        self.n += o.n;
        self.min = match (self.min, o.min) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.max = match (self.max, o.max) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    }
    fn value(&self, measure: Measure) -> Option<f64> {
        let v = match measure {
            Measure::Count => Some(self.count as f64),
            Measure::Sum => Some(self.sum),
            Measure::Avg => (self.n > 0).then(|| self.sum / self.n as f64),
            Measure::Min => self.min,
            Measure::Max => self.max,
        }?;
        Some((v * 100.0).round() / 100.0)
    }
}

/// What a chart counts: a measure, over a number column unless counting.
pub struct Metric<'c> {
    pub measure: Measure,
    pub column: Option<&'c Column>,
}

impl Metric<'_> {
    fn value(&self, id: Uuid) -> Option<f64> {
        self.column.and_then(|c| c.number(id))
    }
    fn describe(&self) -> Value {
        json!({
            "measure": self.measure.as_str(),
            "value_field": self.column.map(|c| c.info.name.clone()),
            "unit": self.column.and_then(|c| c.info.unit.clone()),
        })
    }
}

// ---------------------------------------------------------------- Chart data

/// Buckets of `group`, each optionally split by `split` into parts (one per
/// series). A record with several keys counts under each.
pub fn grouped(
    records: &[&Record],
    group: &Dimension,
    split: Option<&Dimension>,
    metric: &Metric,
) -> Result<Value, String> {
    let mut by_group: HashMap<Option<String>, Stats> = HashMap::new();
    let mut by_series: HashMap<Option<String>, Stats> = HashMap::new();
    let mut cells: HashMap<(Option<String>, Option<String>), Stats> = HashMap::new();
    for r in records {
        let value = metric.value(r.id);
        let groups = group.keys(r.id);
        for g in &groups {
            by_group.entry(g.clone()).or_default().add(value);
        }
        if let Some(split) = split {
            let series = split.keys(r.id);
            for s in &series {
                by_series.entry(s.clone()).or_default().add(value);
                for g in &groups {
                    cells.entry((g.clone(), s.clone())).or_default().add(value);
                }
            }
        }
    }

    let measure = metric.measure;
    let size = |stats: &HashMap<Option<String>, Stats>, k: &Option<String>| {
        stats
            .get(k)
            .and_then(|s| s.value(measure))
            .unwrap_or(f64::MIN)
    };
    let group_keys = group.order(by_group.keys().cloned().collect(), |k| size(&by_group, k))?;

    // Series beyond the palette fold into "Other" (dates never fold: the
    // split of a date dimension is rare and folding would hide time).
    let mut series_keys: Vec<Option<String>> = Vec::new();
    let mut fold: HashSet<Option<String>> = HashSet::new();
    if let Some(split) = split {
        let ordered = split.order(by_series.keys().cloned().collect(), |k| size(&by_series, k))?;
        if ordered.len() > MAX_SERIES && !split.is_date() {
            let (keep, rest) = ordered.split_at(MAX_SERIES - 1);
            series_keys = keep.to_vec();
            fold = rest.iter().cloned().collect();
            series_keys.push(Some(OTHER_KEY.into()));
        } else {
            series_keys = ordered;
        }
    }
    let series_of = |s: &Option<String>| -> Option<String> {
        if fold.contains(s) {
            Some(OTHER_KEY.into())
        } else {
            s.clone()
        }
    };
    let mut folded: HashMap<(Option<String>, Option<String>), Stats> = HashMap::new();
    for ((g, s), stats) in &cells {
        folded
            .entry((g.clone(), series_of(s)))
            .or_default()
            .merge(stats);
    }

    let label = |d: &Dimension, k: &Option<String>| {
        k.as_deref()
            .map(|k| d.label(k))
            .unwrap_or_else(|| "(blank)".into())
    };
    let buckets: Vec<Value> = group_keys
        .iter()
        .map(|g| {
            let stats = by_group.get(g).copied().unwrap_or_default();
            let mut bucket = json!({
                "key": g,
                "label": label(group, g),
                "count": stats.count,
                "value": stats.value(measure).or((measure == Measure::Sum).then_some(0.0)),
            });
            if split.is_some() {
                bucket["parts"] = series_keys
                    .iter()
                    .map(|s| {
                        let stats = folded.get(&(g.clone(), s.clone())).copied();
                        let count = stats.map_or(0, |s| s.count);
                        let value = stats.and_then(|s| s.value(measure));
                        json!({ "count": count, "value": value })
                    })
                    .collect();
            }
            bucket
        })
        .collect();

    let mut out = metric.describe();
    out["records"] = json!(records.len());
    out["group"] = json!({
        "name": group.column.info.name,
        "kind": group.column.info.kind.name(),
        "step": group.step.map(DateStep::as_str),
    });
    out["buckets"] = Value::Array(buckets);
    if let Some(split) = split {
        out["split"] = json!({
            "name": split.column.info.name,
            "kind": split.column.info.kind.name(),
            "step": split.step.map(DateStep::as_str),
        });
        out["series"] = series_keys
            .iter()
            .map(|s| json!({ "key": s, "label": label(split, s) }))
            .collect();
    }
    Ok(out)
}

/// One point per record with both values; `color` splits points into series.
pub fn scatter(records: &[&Record], x: &Column, y: &Column, color: Option<&Dimension>) -> Value {
    let axis_value = |c: &Column, id: Uuid| -> Option<Value> {
        if c.info.kind == Kind::Date {
            c.date(id).map(|d| Value::String(format_date(d)))
        } else {
            c.number(id).map(Value::from)
        }
    };
    let mut points = Vec::new();
    let mut series_count: BTreeMap<Option<String>, u64> = BTreeMap::new();
    let mut total = 0;
    for r in records {
        let (Some(xv), Some(yv)) = (axis_value(x, r.id), axis_value(y, r.id)) else {
            continue;
        };
        total += 1;
        if points.len() >= MAX_POINTS {
            continue;
        }
        let group = color.map(|c| c.keys(r.id).swap_remove(0));
        if let Some(g) = &group {
            *series_count.entry(g.clone()).or_default() += 1;
        }
        points.push(json!({
            "id": r.id,
            "code": r.code,
            "label": r.label,
            "x": xv,
            "y": yv,
            "group": group.flatten(),
        }));
    }
    let series = color.map(|c| {
        let ordered = c
            .order(series_count.keys().cloned().collect(), |k| {
                series_count.get(k).copied().unwrap_or(0) as f64
            })
            .unwrap_or_default();
        ordered
            .iter()
            .map(|k| {
                json!({
                    "key": k,
                    "label": k.as_deref().map(|k| c.label(k)).unwrap_or_else(|| "(blank)".into()),
                })
            })
            .collect::<Vec<_>>()
    });
    let axis = |c: &Column| json!({ "name": c.info.name, "kind": c.info.kind.name(), "unit": c.info.unit });
    json!({
        "x": axis(x),
        "y": axis(y),
        "color": color.map(|c| c.column.info.name.clone()),
        "series": series,
        "points": points,
        "records": records.len(),
        "plotted": total,
        "truncated": total > MAX_POINTS,
    })
}

/// A single number over all (filtered) records.
pub fn kpi(records: &[&Record], metric: &Metric) -> Value {
    let mut stats = Stats::default();
    for r in records {
        stats.add(metric.value(r.id));
    }
    let mut out = metric.describe();
    out["records"] = json!(records.len());
    out["value"] = json!(stats.value(metric.measure));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_steps() {
        let d = NaiveDate::from_ymd_opt(2027, 5, 19).unwrap(); // a Wednesday
        assert_eq!(DateStep::Week.key(d), "2027-05-17");
        assert_eq!(DateStep::Month.key(d), "2027-05-01");
        assert_eq!(DateStep::Quarter.key(d), "2027-04-01");
        assert_eq!(DateStep::Year.key(d), "2027-01-01");
        let q = NaiveDate::from_ymd_opt(2027, 4, 1).unwrap();
        assert_eq!(DateStep::Quarter.label(q), "Q2 2027");
        assert_eq!(DateStep::Quarter.end(q).to_string(), "2027-06-30");
        assert_eq!(DateStep::Month.label(q), "Apr 2027");
    }

    #[test]
    fn stats_merge_keeps_averages_exact() {
        let mut a = Stats::default();
        a.add(Some(1.0));
        a.add(Some(3.0));
        let mut b = Stats::default();
        b.add(Some(8.0));
        b.add(None);
        a.merge(&b);
        assert_eq!(a.value(Measure::Count), Some(4.0));
        assert_eq!(a.value(Measure::Avg), Some(4.0));
        assert_eq!(a.value(Measure::Min), Some(1.0));
        assert_eq!(a.value(Measure::Max), Some(8.0));
    }
}
