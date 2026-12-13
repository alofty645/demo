//! Commentary blocks (`note` dashboard items): a person's text with live
//! values in it, and a red/amber/green flag worked out from rules they set.
//!
//! Config:
//! ```json
//! { "text": "{released_pct} of parts released, {open_cns} change notices open",
//!   "values": [{ "name": "released_pct", "table": "parts", "measure": "percent",
//!                "filters": [{ "column": "lifecycle_state", "values": ["Released"] }] }],
//!   "rag_rules": [{ "value": "open_cns", "operator": "gt", "threshold": 5, "color": "red" }],
//!   "default_color": "green" }
//! ```
//! - `measure`: count | sum | avg | min | max (of `value_field`) | percent
//!   (records matching `filters` out of those matching `of_filters`, default all)
//! - `places`: decimals shown (0-3)
//! - Rules are checked in order and the first match sets the colour, else
//!   `default_color` (none = no flag). A value that can't be worked out matches
//!   no rule.
//!
//! Values use the chart engine over current records, so they follow links and
//! work on Windchill tables. Dashboard filters narrow the values over the
//! tables they apply to (the table's own dashboard; on a shared dashboard,
//! each table that has charts there).
//!
//! Each save keeps a version (`dashboard_note_versions`) with who saved it.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::engine::{
    self, check_filters, describe, parse_filters, Columns, Filter, Kind, Measure, Metric, Schema,
};
use crate::actor::Actor;
use crate::error::{AppError, AppResult};
use crate::models::ItemType;
use crate::routes::items::hydrate::get_item_type_by_slug;

pub const KIND: &str = "note";
const MAX_TEXT: usize = 4000;
const MAX_VALUES: usize = 12;
const MAX_RULES: usize = 10;
const COLORS: [&str; 3] = ["red", "amber", "green"];
const OPERATORS: [&str; 6] = ["lt", "lte", "gt", "gte", "eq", "ne"];

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && name.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The `{name}` placeholders in the text, in order.
pub fn placeholders(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) => {
                let name = after[..end].trim();
                if !name.is_empty() && !name.contains('{') {
                    out.push(name.to_string());
                }
                rest = &after[end + 1..];
            }
            None => break,
        }
    }
    out
}

/// Check a note's config; returns it normalized.
pub async fn validate(pool: &PgPool, config: &Value) -> AppResult<Value> {
    let text = config["text"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    if text.is_empty() {
        return Err(AppError::field("text", "Write the commentary"));
    }
    if text.chars().count() > MAX_TEXT {
        return Err(AppError::field(
            "text",
            format!("Keep the text under {} characters", MAX_TEXT),
        ));
    }

    let inputs = config["values"].as_array().cloned().unwrap_or_default();
    if inputs.len() > MAX_VALUES {
        return Err(AppError::field(
            "values",
            format!("A note can have at most {} live values", MAX_VALUES),
        ));
    }
    let mut schemas: HashMap<String, (ItemType, Schema)> = HashMap::new();
    let mut values = Vec::new();
    let mut names: HashSet<String> = HashSet::new();
    for (i, v) in inputs.iter().enumerate() {
        let err =
            |field: &str, msg: String| AppError::field(format!("values.{}.{}", i, field), msg);
        let name = v["name"].as_str().unwrap_or_default().trim().to_string();
        if !valid_name(&name) {
            return Err(err(
                "name",
                "Name it with lower-case letters, digits and _ (e.g. open_cns)".into(),
            ));
        }
        if !names.insert(name.clone()) {
            return Err(err("name", format!("Two values are called {}", name)));
        }
        let slug = v["table"].as_str().unwrap_or_default().to_string();
        if !schemas.contains_key(&slug) {
            let item_type = match get_item_type_by_slug(pool, &slug).await {
                Err(AppError::NotFound(_)) => {
                    return Err(err("table", "Pick the table to count".into()))
                }
                other => other?,
            };
            let schema = Schema::load(pool, item_type.id).await?;
            schemas.insert(slug.clone(), (item_type, schema));
        }
        let (_, schema) = &schemas[&slug];

        let measure_str = v["measure"].as_str().unwrap_or("count");
        let mut out = serde_json::Map::new();
        out.insert("name".into(), json!(name));
        out.insert("table".into(), json!(slug));
        out.insert("measure".into(), json!(measure_str));
        if measure_str != "percent" {
            let measure = Measure::parse(Some(measure_str)).map_err(|m| err("measure", m))?;
            if measure != Measure::Count {
                let key = v["value_field"].as_str().unwrap_or_default();
                let info = describe(schema, key)
                    .map_err(|_| err("value_field", "Pick a number column".into()))?;
                if info.kind != Kind::Number {
                    return Err(err("value_field", "Pick a number column".into()));
                }
                out.insert("value_field".into(), json!(info.key));
            }
        }
        for key in ["filters", "of_filters"] {
            if key == "of_filters" && measure_str != "percent" {
                continue;
            }
            let filters = parse_filters(&v[key]).map_err(|m| err(key, m))?;
            let filters = check_filters(schema, &filters).map_err(|m| err(key, m))?;
            if !filters.is_empty() {
                out.insert(key.into(), json!(filters));
            }
        }
        if let Some(places) = v["places"].as_u64() {
            out.insert("places".into(), json!(places.min(3)));
        }
        values.push(Value::Object(out));
    }

    for name in placeholders(&text) {
        if !names.contains(&name) {
            return Err(AppError::field(
                "text",
                format!("{{{}}} isn't one of the live values below", name),
            ));
        }
    }

    let rules_in = config["rag_rules"].as_array().cloned().unwrap_or_default();
    if rules_in.len() > MAX_RULES {
        return Err(AppError::field(
            "rag_rules",
            format!("At most {} colour rules", MAX_RULES),
        ));
    }
    let mut rules = Vec::new();
    for (i, r) in rules_in.iter().enumerate() {
        let err = |field: &str, msg: &str| {
            AppError::field(format!("rag_rules.{}.{}", i, field), msg.to_string())
        };
        let value = r["value"].as_str().unwrap_or_default();
        if !names.contains(value) {
            return Err(err("value", "Pick one of the live values"));
        }
        let operator = r["operator"].as_str().unwrap_or_default();
        if !OPERATORS.contains(&operator) {
            return Err(err("operator", "Pick a comparison"));
        }
        let Some(threshold) = r["threshold"].as_f64() else {
            return Err(err("threshold", "Give a number to compare with"));
        };
        let color = r["color"].as_str().unwrap_or_default();
        if !COLORS.contains(&color) {
            return Err(err("color", "Pick red, amber or green"));
        }
        rules.push(
            json!({ "value": value, "operator": operator, "threshold": threshold, "color": color }),
        );
    }
    let default_color = match config["default_color"].as_str() {
        None | Some("") => Value::Null,
        Some(c) if COLORS.contains(&c) => json!(c),
        Some(_) => return Err(AppError::field("default_color", "Pick red, amber or green")),
    };

    Ok(json!({
        "text": text,
        "values": values,
        "rag_rules": rules,
        "default_color": default_color,
    }))
}

/// The live values, the colour and who last saved the note.
pub async fn data(
    pool: &PgPool,
    chart_id: Option<Uuid>,
    config: &Value,
    dashboard: &HashMap<Uuid, Vec<Filter>>,
) -> AppResult<Value> {
    let mut loaded: HashMap<String, Option<(ItemType, Schema, Vec<engine::Record>)>> =
        HashMap::new();
    let mut values = serde_json::Map::new();
    let mut numbers: HashMap<String, Option<f64>> = HashMap::new();
    for v in config["values"].as_array().into_iter().flatten() {
        let name = v["name"].as_str().unwrap_or_default().to_string();
        let slug = v["table"].as_str().unwrap_or_default().to_string();
        if !loaded.contains_key(&slug) {
            let entry = match get_item_type_by_slug(pool, &slug).await {
                Ok(item_type) => {
                    let schema = Schema::load(pool, item_type.id).await?;
                    let records = engine::load_records(pool, &item_type, schema.fields()).await?;
                    Some((item_type, schema, records))
                }
                Err(AppError::NotFound(_)) => None,
                Err(e) => return Err(e),
            };
            loaded.insert(slug.clone(), entry);
        }
        let Some((item_type, schema, records)) = &loaded[&slug] else {
            values.insert(name.clone(), json!({ "problem": "Its table was removed" }));
            numbers.insert(name, None);
            continue;
        };
        // The dashboard's filters for this value's table, if it has any
        let extra: &[Filter] = dashboard
            .get(&item_type.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let result = one_value(pool, schema, records, v, extra).await?;
        match result {
            Ok((number, unit, count)) => {
                values.insert(
                    name.clone(),
                    json!({
                        "value": number,
                        "unit": unit,
                        "records": count,
                        "display": display(number, unit.as_deref(), v),
                    }),
                );
                numbers.insert(name, number);
            }
            Err(problem) => {
                values.insert(name.clone(), json!({ "problem": problem }));
                numbers.insert(name, None);
            }
        }
    }

    let rag = rag(config, &numbers);
    let (updated_by, updated_at) = match chart_id {
        Some(id) => latest_version(pool, id).await?,
        None => (None, None),
    };
    Ok(json!({
        "values": values,
        "rag": rag,
        "updated_by": updated_by,
        "updated_at": updated_at,
    }))
}

/// One value: `(number, unit, records counted)` or a message.
async fn one_value(
    pool: &PgPool,
    schema: &Schema,
    records: &[engine::Record],
    v: &Value,
    extra: &[Filter],
) -> AppResult<Result<(Option<f64>, Option<String>, usize), String>> {
    let mut columns = Columns::new(pool, schema, records);
    let mut filters: Vec<Filter> = extra.to_vec();
    filters.extend(parse_filters(&v["filters"]).unwrap_or_default());
    let matching = match columns.filter(&filters).await? {
        Ok(r) => r,
        Err(m) => return Ok(Err(m)),
    };
    let measure_str = v["measure"].as_str().unwrap_or("count");
    if measure_str == "percent" {
        let mut base: Vec<Filter> = extra.to_vec();
        base.extend(parse_filters(&v["of_filters"]).unwrap_or_default());
        let of = match columns.filter(&base).await? {
            Ok(r) => r,
            Err(m) => return Ok(Err(m)),
        };
        let of_ids: HashSet<Uuid> = of.iter().map(|r| r.id).collect();
        let hits = matching.iter().filter(|r| of_ids.contains(&r.id)).count();
        let pct = (!of.is_empty()).then(|| hits as f64 * 100.0 / of.len() as f64);
        return Ok(Ok((pct, Some("%".into()), of.len())));
    }
    let measure = Measure::parse(Some(measure_str)).unwrap_or(Measure::Count);
    let column = match (measure, v["value_field"].as_str()) {
        (Measure::Count, _) | (_, None) => None,
        (_, Some(key)) => match columns.get(key).await? {
            Ok(c) => Some(c),
            Err(m) => return Ok(Err(m)),
        },
    };
    let metric = Metric {
        measure,
        column: column.as_deref(),
    };
    let out = engine::kpi(&matching, &metric);
    Ok(Ok((
        out["value"].as_f64(),
        out["unit"].as_str().map(String::from),
        matching.len(),
    )))
}

/// "82%", "4", "12.5 kg"; "n/a" when there is nothing to work it out from.
pub fn display(number: Option<f64>, unit: Option<&str>, v: &Value) -> String {
    let Some(n) = number else {
        return "n/a".to_string();
    };
    let places = v["places"].as_u64().map(|p| p.min(3) as usize).unwrap_or(
        if v["measure"].as_str() == Some("avg") {
            1
        } else {
            0
        },
    );
    let rounded = format!("{:.*}", places, n);
    // Thousands separators on the whole part
    let (whole, frac) = rounded.split_once('.').unwrap_or((&rounded, ""));
    let (sign, digits) = whole.strip_prefix('-').map_or(("", whole), |d| ("-", d));
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let number = if frac.is_empty() {
        format!("{}{}", sign, grouped)
    } else {
        format!("{}{}.{}", sign, grouped, frac)
    };
    match unit {
        Some("%") => format!("{}%", number),
        Some(u) if !u.is_empty() => format!("{} {}", number, u),
        _ => number,
    }
}

fn compare(value: f64, operator: &str, threshold: f64) -> bool {
    match operator {
        "lt" => value < threshold,
        "lte" => value <= threshold,
        "gt" => value > threshold,
        "gte" => value >= threshold,
        "eq" => (value - threshold).abs() < 1e-9,
        "ne" => (value - threshold).abs() >= 1e-9,
        _ => false,
    }
}

/// The first rule that matches sets the colour; else the default (or none).
pub fn rag(config: &Value, numbers: &HashMap<String, Option<f64>>) -> Value {
    for (i, rule) in config["rag_rules"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let name = rule["value"].as_str().unwrap_or_default();
        let Some(Some(value)) = numbers.get(name) else {
            continue;
        };
        let operator = rule["operator"].as_str().unwrap_or_default();
        let threshold = rule["threshold"].as_f64().unwrap_or_default();
        if compare(*value, operator, threshold) {
            return json!({ "color": rule["color"], "rule": i });
        }
    }
    match config["default_color"].as_str() {
        Some(c) => json!({ "color": c, "rule": null }),
        None => Value::Null,
    }
}

/// Keep this save of a note.
pub async fn record_version(
    conn: &mut PgConnection,
    chart_id: Uuid,
    title: &str,
    config: &Value,
    actor: &Actor,
) -> AppResult<()> {
    record_version_by(conn, chart_id, title, config, &actor.name, actor.user_ref()).await
}

/// Keep a save of a note by a named person (at publish: the draft's author).
pub async fn record_version_by(
    conn: &mut PgConnection,
    chart_id: Uuid,
    title: &str,
    config: &Value,
    saved_by: &str,
    saved_by_id: Option<Uuid>,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO dashboard_note_versions (id, chart_id, title, config, saved_by, saved_by_id)
           VALUES ($1, $2, $3, $4, $5, $6)"#,
    )
    .bind(Uuid::now_v7())
    .bind(chart_id)
    .bind(title)
    .bind(config)
    .bind(saved_by)
    .bind(saved_by_id)
    .execute(conn)
    .await?;
    Ok(())
}

async fn latest_version(
    pool: &PgPool,
    chart_id: Uuid,
) -> AppResult<(Option<String>, Option<chrono::DateTime<chrono::Utc>>)> {
    let row: Option<(String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT saved_by, saved_at FROM dashboard_note_versions WHERE chart_id = $1 ORDER BY saved_at DESC, id DESC LIMIT 1",
    )
    .bind(chart_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map_or((None, None), |(by, at)| (Some(by), Some(at))))
}

/// `GET /api/dashboard-notes/{chart_id}/versions` → earlier saves, newest first.
pub async fn list_versions(
    axum::extract::State(pool): axum::extract::State<PgPool>,
    axum::extract::Path(chart_id): axum::extract::Path<Uuid>,
) -> AppResult<axum::Json<Vec<Value>>> {
    let kind: Option<String> =
        sqlx::query_scalar("SELECT kind FROM dashboard_charts WHERE id = $1")
            .bind(chart_id)
            .fetch_optional(&pool)
            .await?;
    if kind.as_deref() != Some(KIND) {
        return Err(AppError::NotFound("Note not found".into()));
    }
    let rows: Vec<(String, Value, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        r#"SELECT title, config, saved_by, saved_at FROM dashboard_note_versions
           WHERE chart_id = $1 ORDER BY saved_at DESC, id DESC LIMIT 50"#,
    )
    .bind(chart_id)
    .fetch_all(&pool)
    .await?;
    Ok(axum::Json(
        rows.into_iter()
            .map(|(title, config, saved_by, saved_at)| {
                json!({ "title": title, "text": config["text"], "saved_by": saved_by, "saved_at": saved_at })
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_placeholders() {
        assert_eq!(
            placeholders("{a} of parts, {b_2} open {"),
            vec!["a".to_string(), "b_2".to_string()]
        );
        assert!(valid_name("open_cns"));
        assert!(!valid_name("Open"));
        assert!(!valid_name("2x"));
    }

    #[test]
    fn formats_values() {
        let pct = json!({ "measure": "percent" });
        assert_eq!(display(Some(82.36), Some("%"), &pct), "82%");
        assert_eq!(display(Some(12345.0), None, &json!({})), "12,345");
        assert_eq!(
            display(Some(4.26), Some("kg"), &json!({ "measure": "avg" })),
            "4.3 kg"
        );
        assert_eq!(display(None, None, &json!({})), "n/a");
    }

    #[test]
    fn first_matching_rule_wins() {
        let config = json!({
            "rag_rules": [
                { "value": "failed", "operator": "gt", "threshold": 5.0, "color": "red" },
                { "value": "failed", "operator": "gt", "threshold": 0.0, "color": "amber" }
            ],
            "default_color": "green"
        });
        let mut n = HashMap::new();
        n.insert("failed".to_string(), Some(3.0));
        assert_eq!(rag(&config, &n)["color"], "amber");
        n.insert("failed".to_string(), Some(9.0));
        assert_eq!(rag(&config, &n)["color"], "red");
        n.insert("failed".to_string(), Some(0.0));
        assert_eq!(rag(&config, &n)["color"], "green");
        n.insert("failed".to_string(), None);
        assert_eq!(rag(&config, &n)["color"], "green");
    }
}
