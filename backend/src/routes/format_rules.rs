//! Conditional formatting. Each table keeps one ordered list of rules that
//! colour a cell (or its whole row) when a column's value meets a condition,
//! compared with a fixed value or with another column of the same record.
//! The browser applies them; the server only checks that they make sense.
//!
//! Rule: `{ field_key, operator, value?, compare_to?, color, apply_to }`
//! - `operator`: `lt` `lte` `gt` `gte` `eq` `ne` (numbers, dates, text),
//!   `contains` (text), `blank`, `not_blank`
//! - `value`: a number, date (`YYYY-MM-DD`) or text; or `compare_to`: another
//!   column's key (numbers and dates only)
//! - `color`: `red` `amber` `green` `blue` `purple` `grey`
//! - `apply_to`: `cell` (default) or `row`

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

use crate::actor::Actor;
use crate::audit::insert_outbox;
use crate::design::table::{self, TableOp};
use crate::design::{DesignPolicy, DraftParam};
use crate::error::{AppError, AppResult};
use crate::models::FieldDefinition;
use crate::routes::items::hydrate::{get_fields_for_type, get_item_type_by_slug};

const MAX_RULES: usize = 30;
const OPERATORS: [&str; 9] = [
    "lt",
    "lte",
    "gt",
    "gte",
    "eq",
    "ne",
    "contains",
    "blank",
    "not_blank",
];
const ORDERED: [&str; 4] = ["lt", "lte", "gt", "gte"];
const COLORS: [&str; 6] = ["red", "amber", "green", "blue", "purple", "grey"];
/// Column types whose values compare as numbers
const NUMERIC: [&str; 4] = ["number", "unit_number", "formula", "lookup"];

#[derive(Debug, Clone, Serialize)]
pub struct FormatRules {
    pub rules: Vec<Value>,
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormatRulesInput {
    pub rules: Vec<RuleInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleInput {
    pub field_key: String,
    pub operator: String,
    #[serde(default)]
    pub value: Value,
    #[serde(default)]
    pub compare_to: Option<String>,
    pub color: String,
    #[serde(default)]
    pub apply_to: Option<String>,
}

/// `GET /api/item-types/{slug}/format-rules` (`?draft=` shows a table design
/// draft's rules)
pub async fn get_format_rules(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(dq): DraftParam,
) -> AppResult<Json<FormatRules>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut tx = pool.begin().await?;
    table::apply_read_draft(&mut tx, &dq, item_type.id).await?;
    let rules = read_format_rules(&mut tx, item_type.id).await?;
    tx.rollback().await?;
    Ok(Json(rules))
}

pub(crate) async fn read_format_rules(
    conn: &mut PgConnection,
    item_type_id: Uuid,
) -> AppResult<FormatRules> {
    let row: Option<(Value, DateTime<Utc>)> =
        sqlx::query_as("SELECT rules, updated_at FROM format_rules WHERE item_type_id = $1")
            .bind(item_type_id)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(match row {
        Some((rules, at)) => FormatRules {
            rules: rules.as_array().cloned().unwrap_or_default(),
            updated_at: Some(at),
        },
        None => FormatRules {
            rules: vec![],
            updated_at: None,
        },
    })
}

/// `PUT /api/item-types/{slug}/format-rules` `{ rules }`: replace the table's
/// rules (in order; earlier rules win when two colour the same cell).
pub async fn put_format_rules(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path(slug): Path<String>,
    Query(dq): DraftParam,
    Json(input): Json<FormatRulesInput>,
) -> AppResult<Json<FormatRules>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let op = TableOp::FormatRules { input };
    let written = table::write(&pool, policy, &dq, item_type.id, &actor, op).await?;
    Ok(Json(written.state.format_rules))
}

/// [`put_format_rules`] in the caller's transaction.
pub(crate) async fn apply_format_rules(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    input: &FormatRulesInput,
    actor: &Actor,
) -> AppResult<()> {
    let fields = get_fields_for_type(&mut *conn, item_type_id).await?;
    if input.rules.len() > MAX_RULES {
        return Err(AppError::field(
            "rules",
            format!("A table holds at most {} formatting rules", MAX_RULES),
        ));
    }
    let mut errors = HashMap::new();
    let mut rules = Vec::with_capacity(input.rules.len());
    for (i, rule) in input.rules.iter().enumerate() {
        match check_rule(rule, &fields) {
            Ok(v) => rules.push(v),
            Err(msg) => {
                errors.insert(format!("{}", i), msg);
            }
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }

    sqlx::query(
        r#"INSERT INTO format_rules (item_type_id, rules, updated_by_id, updated_at)
           VALUES ($1, $2, $3, now())
           ON CONFLICT (item_type_id) DO UPDATE
             SET rules = EXCLUDED.rules, updated_by_id = EXCLUDED.updated_by_id, updated_at = now()"#,
    )
    .bind(item_type_id)
    .bind(Value::Array(rules.clone()))
    .bind(actor.user_ref())
    .execute(&mut *conn)
    .await?;
    insert_outbox(
        conn,
        "item_type",
        item_type_id,
        "FORMAT_RULES_CHANGED",
        json!({ "rules": rules.len(), "by": actor.user_ref() }),
    )
    .await?;
    Ok(())
}

/// One rule as stored, or the reason it was refused.
fn check_rule(rule: &RuleInput, fields: &[FieldDefinition]) -> Result<Value, String> {
    let field = fields
        .iter()
        .find(|f| f.key == rule.field_key)
        .ok_or_else(|| format!("No column '{}' on this table", rule.field_key))?;
    if field.data_type == "record_link" || field.data_type == "windchill" {
        return Err(format!("{} can't be used in a formatting rule", field.name));
    }
    let op = rule.operator.as_str();
    if !OPERATORS.contains(&op) {
        return Err(format!("Unknown condition '{}'", op));
    }
    if !COLORS.contains(&rule.color.as_str()) {
        return Err(format!("Unknown colour '{}'", rule.color));
    }
    let apply_to = rule.apply_to.as_deref().unwrap_or("cell");
    if apply_to != "cell" && apply_to != "row" {
        return Err("apply_to must be cell or row".into());
    }
    let numeric = NUMERIC.contains(&field.data_type.as_str());
    let date = field.data_type == "date";
    if ORDERED.contains(&op) && !numeric && !date {
        return Err(format!(
            "{} isn't a number or date, so it can't be greater or less than",
            field.name
        ));
    }
    if op == "contains" && (numeric || date || field.data_type == "boolean") {
        return Err(format!("'contains' only works on text, not {}", field.name));
    }

    let mut out = json!({
        "field_key": field.key,
        "operator": op,
        "color": rule.color,
        "apply_to": apply_to,
    });
    if op == "blank" || op == "not_blank" {
        return Ok(out);
    }
    if let Some(other) = rule.compare_to.as_deref().filter(|c| !c.is_empty()) {
        let o = fields
            .iter()
            .find(|f| f.key == other)
            .ok_or_else(|| format!("No column '{}' to compare with", other))?;
        let o_numeric = NUMERIC.contains(&o.data_type.as_str());
        let o_date = o.data_type == "date";
        if !((numeric && o_numeric) || (date && o_date)) {
            return Err(format!(
                "{} and {} can't be compared: both must be numbers or both dates",
                field.name, o.name
            ));
        }
        out["compare_to"] = json!(o.key);
        return Ok(out);
    }
    let value = match (&rule.value, numeric, date) {
        (Value::Number(_), true, _) => rule.value.clone(),
        (Value::String(s), true, _) => json!(s
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("'{}' isn't a number", s))?),
        (Value::String(s), _, true) => {
            chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
                .map_err(|_| format!("'{}' isn't a date (YYYY-MM-DD)", s))?;
            json!(s.trim())
        }
        (Value::Bool(_), false, false) if field.data_type == "boolean" => rule.value.clone(),
        (Value::String(s), false, false) if !s.trim().is_empty() => json!(s.trim()),
        _ => return Err(format!("Give a value to compare {} with", field.name)),
    };
    out["value"] = value;
    Ok(out)
}
