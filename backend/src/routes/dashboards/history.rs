//! "Over time" (`history`) charts: how a table's records stood at the end of
//! each day, rebuilt from the audit log on request.
//!
//! Each record's values are walked back from what it holds now, undoing every
//! later `UPDATE_FIELD` (and import update) row, so the chart works for any
//! past day without storing copies. Windchill tables get history the same way:
//! the scheduled sync writes an `UPDATE_FIELD` row whenever a Windchill state or
//! revision moves. Lifecycle state is replayed forward from creation (submit,
//! approve, reject, release, revise).
//!
//! The data has the same shape as a split `trend` chart (day buckets, one part
//! per value), so the browser draws it with the same chart and table.
//!
//! Limits: own text, choice and yes/no columns or lifecycle state to split by;
//! own number columns to measure; at most 365 days; records the filters keep
//! are chosen by their values now (like the progress line chart).

use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use super::engine::{Measure, Schema, LIFECYCLE_KEY, LIFECYCLE_ORDER, OTHER_KEY};
use crate::error::AppResult;
use crate::models::FieldDefinition;

/// Days shown at most, ending today.
const MAX_DAYS: i64 = 365;
/// Series past this fold into "Other".
const MAX_SERIES: usize = 8;
const GROUP_TYPES: [&str; 3] = ["text", "enum", "boolean"];
const NUMBER_TYPES: [&str; 2] = ["number", "unit_number"];

/// A column a history chart can split by, or a message.
pub fn group_field<'s>(
    schema: &'s Schema,
    key: &str,
) -> Result<Option<&'s FieldDefinition>, String> {
    if key == LIFECYCLE_KEY {
        return Ok(None);
    }
    match schema.fields().iter().find(|f| f.key == key) {
        Some(f) if GROUP_TYPES.contains(&f.data_type.as_str()) => Ok(Some(f)),
        Some(f) => Err(format!(
            "'{}' can't split a history chart: pick a text, choice or yes/no column of this table",
            f.name
        )),
        None => Err("A column this chart uses was removed.".into()),
    }
}

/// A column a history chart can measure, or a message.
pub fn value_field<'s>(schema: &'s Schema, key: &str) -> Result<&'s FieldDefinition, String> {
    match schema.fields().iter().find(|f| f.key == key) {
        Some(f) if NUMBER_TYPES.contains(&f.data_type.as_str()) => Ok(f),
        Some(f) => Err(format!(
            "'{}' can't be measured over time: pick a number column of this table",
            f.name
        )),
        None => Err("A column this chart uses was removed.".into()),
    }
}

/// One record's values from `from` until the next entry.
#[derive(Clone, Debug)]
struct Point {
    from: DateTime<Utc>,
    group: Option<String>,
    number: Option<f64>,
}

fn group_key(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.get("value").and_then(Value::as_f64))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// Lifecycle state after an audit action (forward replay).
fn next_state(action: &str, current: &str) -> String {
    match action {
        "SUBMIT" => "InReview",
        "REJECT" => "Draft",
        "APPROVE" | "RELEASE" => "Released",
        "REVISE" => "Draft",
        "OBSOLETE" => "Obsolete",
        _ => current,
    }
    .to_string()
}

/// The data for a `history` chart over the records `codes` names.
pub async fn data(
    pool: &PgPool,
    item_type_id: Uuid,
    is_external: bool,
    schema: &Schema,
    config: &Value,
    codes: &[String],
    tz: &str,
) -> AppResult<Result<Value, String>> {
    let group_key_name = config["group_by"].as_str().filter(|s| !s.is_empty());
    let group = match group_key_name.map(|k| group_field(schema, k)).transpose() {
        Ok(g) => g.flatten(),
        Err(m) => return Ok(Err(m)),
    };
    let lifecycle = group_key_name == Some(LIFECYCLE_KEY);
    let measure = Measure::parse(config["measure"].as_str()).unwrap_or(Measure::Count);
    let value = match measure {
        Measure::Count => None,
        _ => match value_field(schema, config["value_field"].as_str().unwrap_or_default()) {
            Ok(f) => Some(f),
            Err(m) => return Ok(Err(m)),
        },
    };
    let group_db_key = group.map(|f| f.key.clone());
    let value_db_key = value.map(|f| f.key.clone());

    // Each record now
    let current: Vec<(String, Value, String, Uuid)> = sqlx::query_as(
        r#"SELECT item_code, properties, lifecycle_state, id FROM items
           WHERE item_type_id = $1 AND is_latest AND item_code = ANY($2)"#,
    )
    .bind(item_type_id)
    .bind(codes)
    .fetch_all(pool)
    .await?;

    // Every change that matters, oldest first
    #[allow(clippy::type_complexity)]
    let events: Vec<(
        String,
        Uuid,
        String,
        Option<String>,
        Option<Value>,
        DateTime<Utc>,
    )> = sqlx::query_as(
        r#"SELECT i.item_code, a.item_id, a.action, a.field_key, a.old_value, a.changed_at
               FROM audit_logs a JOIN items i ON i.id = a.item_id
               WHERE i.item_type_id = $1 AND i.item_code = ANY($2)
                 AND a.action IN ('CREATE', 'IMPORT', 'UPDATE_FIELD', 'SUBMIT', 'APPROVE',
                                  'REJECT', 'RELEASE', 'REVISE', 'OBSOLETE')
               ORDER BY a.changed_at, a.id"#,
    )
    .bind(item_type_id)
    .bind(codes)
    .fetch_all(pool)
    .await?;
    // When each record first existed, for records with no creation row
    let first_seen: HashMap<String, DateTime<Utc>> = sqlx::query_as(
        r#"SELECT item_code, min(created_at) FROM items
           WHERE item_type_id = $1 AND item_code = ANY($2) GROUP BY item_code"#,
    )
    .bind(item_type_id)
    .bind(codes)
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect();

    let mut by_code: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, e) in events.iter().enumerate() {
        by_code.entry(e.0.as_str()).or_default().push(i);
    }

    // Each record's timeline: values from each change onwards, oldest first
    let mut timelines: Vec<Vec<Point>> = Vec::with_capacity(current.len());
    let mut earliest: Option<DateTime<Utc>> = None;
    for (code, props, state_now, latest_id) in &current {
        let idx = by_code.get(code.as_str()).cloned().unwrap_or_default();
        let born = idx
            .iter()
            .map(|&i| &events[i])
            .find(|e| e.2 == "CREATE" || (e.2 == "IMPORT" && e.4.is_none()))
            .map(|e| e.5)
            .or_else(|| first_seen.get(code).copied())
            .unwrap_or_else(Utc::now);
        earliest = Some(earliest.map_or(born, |e| e.min(born)));

        // Property values walked back from now
        let mut g = group_db_key
            .as_ref()
            .and_then(|k| props.get(k))
            .and_then(group_key);
        let mut n = value_db_key
            .as_ref()
            .and_then(|k| props.get(k))
            .and_then(number);
        let mut backwards: Vec<Point> = Vec::new();
        for &i in idx.iter().rev() {
            let (_, _, action, field, old, at) = &events[i];
            if *at <= born {
                break;
            }
            let mut touched = false;
            let undo = |key: &Option<String>| -> Option<Option<Value>> {
                let key = key.as_ref()?;
                match action.as_str() {
                    "UPDATE_FIELD" if field.as_ref() == Some(key) => {
                        Some(old.clone().filter(|v| !v.is_null()))
                    }
                    "IMPORT" => old
                        .as_ref()
                        .and_then(|o| o.get(key))
                        .map(|v| Some(v.clone()).filter(|v| !v.is_null())),
                    _ => None,
                }
            };
            if let Some(before) = undo(&group_db_key) {
                backwards.push(Point {
                    from: *at,
                    group: g.clone(),
                    number: n,
                });
                g = before.as_ref().and_then(group_key);
                touched = true;
            }
            if let Some(before) = undo(&value_db_key) {
                if !touched {
                    backwards.push(Point {
                        from: *at,
                        group: g.clone(),
                        number: n,
                    });
                }
                n = before.as_ref().and_then(number);
            }
        }
        backwards.push(Point {
            from: born,
            group: g,
            number: n,
        });
        backwards.reverse();
        let mut timeline = backwards;

        // Lifecycle replayed forward, then merged in as the group
        if lifecycle {
            let mut state = if is_external { "Released" } else { "Draft" }.to_string();
            let mut points = vec![Point {
                from: born,
                group: Some(state.clone()),
                number: None,
            }];
            for &i in &idx {
                let (_, item_id, action, _, _, at) = &events[i];
                if *at <= born || is_external {
                    continue;
                }
                // An older revision going obsolete isn't the record's state
                if action == "OBSOLETE" && item_id != latest_id {
                    continue;
                }
                let next = next_state(action, &state);
                if next != state {
                    state = next;
                    points.push(Point {
                        from: *at,
                        group: Some(state.clone()),
                        number: None,
                    });
                }
            }
            // The record's state now is the truth for today
            if let Some(last) = points.last_mut() {
                if last.group.as_deref() != Some(state_now) {
                    points.push(Point {
                        from: Utc::now(),
                        group: Some(state_now.clone()),
                        number: None,
                    });
                }
            }
            timeline = merge_lifecycle(&timeline, &points);
        }
        timelines.push(timeline);
    }

    // Day ends in the viewer's time zone
    let today: NaiveDate = sqlx::query_scalar("SELECT (now() AT TIME ZONE $1)::date")
        .bind(tz)
        .fetch_one(pool)
        .await?;
    let first: NaiveDate = match earliest {
        Some(t) => {
            sqlx::query_scalar("SELECT ($1 AT TIME ZONE $2)::date")
                .bind(t)
                .bind(tz)
                .fetch_one(pool)
                .await?
        }
        None => today,
    };
    let start = first.max(today - chrono::Days::new(MAX_DAYS as u64 - 1));
    let days: Vec<(NaiveDate, DateTime<Utc>)> = sqlx::query_as(
        r#"SELECT d::date, ((d::date + 1)::timestamp AT TIME ZONE $3)
           FROM generate_series($1::date, $2::date, interval '1 day') d"#,
    )
    .bind(start)
    .bind(today)
    .bind(tz)
    .fetch_all(pool)
    .await?;

    // Sample every record at each day end
    let mut rows: Vec<Vec<(Option<String>, Option<f64>)>> = vec![Vec::new(); days.len()];
    for timeline in &timelines {
        let mut at = 0usize;
        for (d, (_, end)) in days.iter().enumerate() {
            if timeline.first().is_none_or(|p| p.from >= *end) {
                continue; // not created yet
            }
            while at + 1 < timeline.len() && timeline[at + 1].from < *end {
                at += 1;
            }
            let p = &timeline[at];
            rows[d].push((p.group.clone(), p.number));
        }
    }

    // Series: fixed order for choices and lifecycle, else largest today first
    let fixed: Option<Vec<String>> = if lifecycle {
        Some(LIFECYCLE_ORDER.iter().map(|(k, _)| k.to_string()).collect())
    } else {
        group
            .filter(|f| f.data_type == "enum")
            .and_then(|f| f.config["options"].as_array().cloned())
            .map(|o| {
                o.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
    };
    let mut keys: Vec<Option<String>> = Vec::new();
    if group.is_some() || lifecycle {
        let mut seen: HashMap<Option<String>, (usize, usize)> = HashMap::new();
        for (d, day) in rows.iter().enumerate() {
            for (g, _) in day {
                let e = seen.entry(g.clone()).or_insert((0, d));
                if d == rows.len() - 1 {
                    e.0 += 1;
                }
            }
        }
        keys = seen.keys().cloned().collect();
        keys.sort_by(|a, b| {
            let rank = |k: &Option<String>| -> (usize, usize, i64, String) {
                let fixed_pos = match (k, &fixed) {
                    (Some(k), Some(f)) => f.iter().position(|o| o == k).unwrap_or(f.len()),
                    _ => 0,
                };
                (
                    k.is_none() as usize,
                    fixed_pos,
                    -(seen[k].0 as i64),
                    k.clone().unwrap_or_default(),
                )
            };
            rank(a).cmp(&rank(b))
        });
    }
    let folded = keys.len() > MAX_SERIES;
    let shown_keys: Vec<Option<String>> = if folded {
        keys[..MAX_SERIES - 1].to_vec()
    } else {
        keys.clone()
    };
    let series_of = |g: &Option<String>| -> usize {
        shown_keys
            .iter()
            .position(|k| k == g)
            .unwrap_or(shown_keys.len())
    };
    let n_series = shown_keys.len() + folded as usize;

    let measure_of = |values: &[f64], count: usize| -> Option<f64> {
        match measure {
            Measure::Count => Some(count as f64),
            Measure::Sum => Some(values.iter().sum()),
            Measure::Avg => {
                (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
            }
            Measure::Min => values.iter().copied().reduce(f64::min),
            Measure::Max => values.iter().copied().reduce(f64::max),
        }
    };
    let buckets: Vec<Value> = days
        .iter()
        .zip(&rows)
        .map(|((d, _), day)| {
            let all: Vec<f64> = day.iter().filter_map(|(_, n)| *n).collect();
            let mut bucket = json!({
                "key": d.to_string(),
                "label": d.format("%-d %b %Y").to_string(),
                "count": day.len(),
                "value": measure_of(&all, day.len()),
            });
            if n_series > 0 {
                let mut parts: Vec<(usize, Vec<f64>)> = vec![(0, Vec::new()); n_series];
                for (g, n) in day {
                    let s = series_of(g);
                    parts[s].0 += 1;
                    if let Some(n) = n {
                        parts[s].1.push(*n);
                    }
                }
                bucket["parts"] = Value::Array(
                    parts
                        .iter()
                        .map(|(c, v)| json!({ "count": c, "value": measure_of(v, *c) }))
                        .collect(),
                );
            }
            bucket
        })
        .collect();

    let label = |k: &Option<String>| -> String {
        match k {
            None => "(blank)".into(),
            Some(k) if lifecycle => LIFECYCLE_ORDER
                .iter()
                .find(|(key, _)| key == k)
                .map(|(_, l)| l.to_string())
                .unwrap_or_else(|| k.clone()),
            Some(k) if group.is_some_and(|f| f.data_type == "boolean") => {
                if k == "true" { "Yes" } else { "No" }.into()
            }
            Some(k) => k.clone(),
        }
    };
    let mut out = json!({
        "measure": measure.as_str(),
        "value_field": value_db_key,
        "unit": value.and_then(|f| f.config["unit"].as_str()),
        "records": current.len(),
        "group": { "name": "Date", "kind": "date", "step": "day" },
        "buckets": buckets,
    });
    if n_series > 0 {
        let mut series: Vec<Value> = shown_keys
            .iter()
            .map(|k| json!({ "key": k, "label": label(k) }))
            .collect();
        if folded {
            series.push(json!({ "key": OTHER_KEY, "label": "Other" }));
        }
        let (name, kind) = if lifecycle {
            ("Lifecycle state".to_string(), "lifecycle")
        } else {
            let f = group.expect("a group column when not lifecycle");
            let kind = match f.data_type.as_str() {
                "enum" => "choice",
                "boolean" => "yes/no",
                _ => "text",
            };
            (f.name.clone(), kind)
        };
        out["split"] = json!({ "name": name, "kind": kind, "step": null });
        out["series"] = Value::Array(series);
    }
    Ok(Ok(out))
}

/// Puts the lifecycle state in as each point's group, keeping the numbers.
fn merge_lifecycle(values: &[Point], states: &[Point]) -> Vec<Point> {
    let mut times: Vec<DateTime<Utc>> =
        values.iter().chain(states.iter()).map(|p| p.from).collect();
    times.sort();
    times.dedup();
    let at = |list: &[Point], t: DateTime<Utc>| -> Option<Point> {
        list.iter().rev().find(|p| p.from <= t).cloned()
    };
    times
        .into_iter()
        .map(|t| Point {
            from: t,
            group: at(states, t).and_then(|p| p.group),
            number: at(values, t).and_then(|p| p.number),
        })
        .collect()
}
