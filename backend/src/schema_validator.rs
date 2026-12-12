use crate::error::{AppError, AppResult};
use crate::models::FieldDefinition;
use serde_json::Value;
use std::collections::HashMap;
use uuid::Uuid;

/// Validate field configuration based on data type
pub async fn validate_field_config(
    data_type: &str,
    config: &Value,
    item_type_id: Uuid,
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> AppResult<Value> {
    let rules = validate_rules(data_type, config)?;
    let mut result = validate_type_config(data_type, config, item_type_id, tx).await?;
    if let Some(obj) = result.as_object_mut() {
        obj.extend(rules);
    }
    Ok(result)
}

/// Rule keys and the data types each applies to.
const RULES: &[(&str, &[&str])] = &[
    ("unique", &["text", "number"]),
    ("min", &["number", "unit_number"]),
    ("max", &["number", "unit_number"]),
    ("pattern", &["text"]),
    ("pattern_hint", &["text"]),
    ("allow_multiple", &["record_link"]),
];

/// Check the column-rule keys in `config` and return the normalized rules.
/// Rules that are off (false, null, empty) are dropped.
fn validate_rules(data_type: &str, config: &Value) -> AppResult<serde_json::Map<String, Value>> {
    let mut rules = serde_json::Map::new();
    let Some(obj) = config.as_object() else {
        return Ok(rules);
    };

    for (key, types) in RULES {
        let Some(value) = obj.get(*key).filter(|v| !v.is_null()) else {
            continue;
        };
        if !types.contains(&data_type) {
            return Err(config_error(format!(
                "'{}' does not apply to {} columns",
                key, data_type
            )));
        }
        match *key {
            "unique" | "allow_multiple" => {
                let on = value
                    .as_bool()
                    .ok_or_else(|| config_error(format!("'{}' must be true or false", key)))?;
                if on {
                    rules.insert(key.to_string(), Value::Bool(true));
                }
            }
            "min" | "max" => {
                value
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| config_error(format!("'{}' must be a number", key)))?;
                rules.insert(key.to_string(), value.clone());
            }
            "pattern" | "pattern_hint" => {
                let s = value
                    .as_str()
                    .ok_or_else(|| config_error(format!("'{}' must be text", key)))?
                    .trim();
                if s.is_empty() {
                    continue;
                }
                if *key == "pattern" && compile_pattern(s).is_err() {
                    return Err(config_error(
                        "Pattern is not a valid regular expression".to_string(),
                    ));
                }
                rules.insert(key.to_string(), Value::String(s.to_string()));
            }
            _ => {}
        }
    }

    if let (Some(min), Some(max)) = (
        rules.get("min").and_then(|v| v.as_f64()),
        rules.get("max").and_then(|v| v.as_f64()),
    ) {
        if min > max {
            return Err(config_error("Min cannot be greater than max".to_string()));
        }
    }
    if rules.contains_key("pattern_hint") && !rules.contains_key("pattern") {
        rules.remove("pattern_hint");
    }

    Ok(rules)
}

/// Compile a column pattern. The whole value must match, so `BRK-\d{4}`
/// accepts "BRK-1042" but not "XBRK-10420".
pub fn compile_pattern(pattern: &str) -> Result<regex::Regex, regex::Error> {
    regex::RegexBuilder::new(&format!("^(?:{})$", pattern))
        .size_limit(1 << 20)
        .build()
}

/// The message shown when a value doesn't match the column's pattern.
pub fn pattern_message(field: &FieldDefinition) -> String {
    field
        .config
        .get("pattern_hint")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Doesn't match the required format")
        .to_string()
}

fn format_bound(v: &Value) -> String {
    match v.as_f64() {
        Some(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
        _ => v.to_string(),
    }
}

/// Check a validated number or unit_number value against the field's min/max.
pub fn check_range(value: &Value, field: &FieldDefinition) -> Result<(), String> {
    let n = match value {
        Value::Number(n) => n.as_f64(),
        Value::Object(o) => o.get("value").and_then(|v| v.as_f64()),
        _ => None,
    };
    let Some(n) = n else {
        return Ok(());
    };
    if let Some(min) = field.config.get("min") {
        if min.as_f64().is_some_and(|m| n < m) {
            return Err(format!("Must be at least {}", format_bound(min)));
        }
    }
    if let Some(max) = field.config.get("max") {
        if max.as_f64().is_some_and(|m| n > m) {
            return Err(format!("Must be at most {}", format_bound(max)));
        }
    }
    Ok(())
}

/// Check a validated text value against the field's pattern.
fn check_pattern(value: &Value, field: &FieldDefinition) -> Result<(), String> {
    let (Some(pattern), Some(s)) = (
        field.config.get("pattern").and_then(|v| v.as_str()),
        value.as_str(),
    ) else {
        return Ok(());
    };
    let re = compile_pattern(pattern).map_err(|_| "Invalid field configuration".to_string())?;
    if re.is_match(s) {
        Ok(())
    } else {
        Err(pattern_message(field))
    }
}

/// Validate the type-specific (non-rule) part of a field's config.
async fn validate_type_config(
    data_type: &str,
    config: &Value,
    item_type_id: Uuid,
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> AppResult<Value> {
    match data_type {
        "text" | "number" | "boolean" | "date" => {
            // No config needed
            Ok(Value::Object(serde_json::Map::new()))
        }
        "enum" => {
            let options = config
                .get("options")
                .and_then(|v| v.as_array())
                .ok_or_else(|| AppError::field("config", "Enum requires 'options' array"))?;

            if options.is_empty() {
                return Err(AppError::field("config", "Enum options cannot be empty"));
            }

            // Validate all options are unique strings
            let mut seen = std::collections::HashSet::new();
            for opt in options {
                let s = opt
                    .as_str()
                    .ok_or_else(|| AppError::field("config", "Enum options must be strings"))?;
                if !seen.insert(s) {
                    return Err(AppError::field(
                        "config",
                        format!("Duplicate enum option: {}", s),
                    ));
                }
            }

            Ok(serde_json::json!({ "options": options }))
        }
        "unit_number" => {
            let unit = config
                .get("unit")
                .and_then(|v| v.as_str())
                .ok_or_else(|| AppError::field("config", "unit_number requires 'unit' string"))?;

            Ok(serde_json::json!({ "unit": unit }))
        }
        "record_link" => {
            let target_type_id = config
                .get("target_item_type_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    AppError::field("config", "record_link requires 'target_item_type_id'")
                })?;

            let target_uuid = Uuid::parse_str(target_type_id)
                .map_err(|_| AppError::field("config", "Invalid target_item_type_id UUID"))?;

            // Verify target type exists
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM item_types WHERE id = $1)")
                    .bind(target_uuid)
                    .fetch_one(&mut **tx)
                    .await?;

            if !exists {
                return Err(AppError::field("config", "Target table does not exist"));
            }

            // display_field_key is optional; when given it must exist on the target type
            let mut result = serde_json::json!({ "target_item_type_id": target_type_id });
            if let Some(display_field_key) =
                config.get("display_field_key").and_then(|v| v.as_str())
            {
                let field_exists: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM field_definitions WHERE item_type_id = $1 AND key = $2)",
                )
                .bind(target_uuid)
                .bind(display_field_key)
                .fetch_one(&mut **tx)
                .await?;

                if !field_exists {
                    return Err(config_error(format!(
                        "display_field_key '{}' not found on target type",
                        display_field_key
                    )));
                }
                result["display_field_key"] = Value::String(display_field_key.to_string());
            }

            Ok(result)
        }
        "formula" => {
            let expression = config
                .get("expression")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let fields: Vec<FieldDefinition> = sqlx::query_as(&format!(
                "SELECT {} FROM field_definitions WHERE item_type_id = $1",
                crate::models::FIELD_COLUMNS
            ))
            .bind(item_type_id)
            .fetch_all(&mut **tx)
            .await?;
            let (_, expression, refs) = crate::formula::parse(expression, &fields)
                .map_err(|m| AppError::field("expression", m))?;
            let mut result = serde_json::json!({ "expression": expression, "refs": refs });
            if let Some(unit) = config
                .get("unit")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|u| !u.is_empty())
            {
                if unit.chars().count() > 20 {
                    return Err(AppError::field("unit", "Keep the unit under 20 characters"));
                }
                result["unit"] = Value::String(unit.to_string());
            }
            Ok(result)
        }
        "lookup" => {
            let link_field_key = config
                .get("link_field_key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| config_error("lookup requires 'link_field_key'".to_string()))?;
            let target_field_key = config
                .get("target_field_key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| config_error("lookup requires 'target_field_key'".to_string()))?;

            // The link field must be a record_link on this type
            let link_config: Option<Value> = sqlx::query_scalar(
                "SELECT config FROM field_definitions WHERE item_type_id = $1 AND key = $2 AND data_type = 'record_link'",
            )
            .bind(item_type_id)
            .bind(link_field_key)
            .fetch_optional(&mut **tx)
            .await?;
            let link_config = link_config.ok_or_else(|| {
                config_error(format!(
                    "'{}' is not a record_link field on this table",
                    link_field_key
                ))
            })?;
            let target_type_id = link_config
                .get("target_item_type_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or_else(|| config_error("Link field has invalid configuration".to_string()))?;

            // The target field must exist on the linked type and hold a value
            let target_data_type: Option<String> = sqlx::query_scalar(
                "SELECT data_type FROM field_definitions WHERE item_type_id = $1 AND key = $2",
            )
            .bind(target_type_id)
            .bind(target_field_key)
            .fetch_optional(&mut **tx)
            .await?;
            match target_data_type.as_deref() {
                None => {
                    return Err(config_error(format!(
                        "target_field_key '{}' not found on linked table",
                        target_field_key
                    )))
                }
                Some("record_link") => {
                    return Err(config_error(
                        "A lookup cannot target a record_link field".to_string(),
                    ))
                }
                _ => {}
            }

            // A rollup summarises the linked records' values instead of listing them
            let aggregate = match config.get("aggregate") {
                None | Some(Value::Null) => None,
                Some(Value::String(a)) if a.is_empty() => None,
                Some(Value::String(a)) if crate::graph_engine::AGGREGATES.contains(&a.as_str()) => {
                    Some(a.clone())
                }
                Some(_) => {
                    return Err(config_error(
                        "aggregate must be one of sum, avg, min, max, count".to_string(),
                    ))
                }
            };
            if let Some(a) = &aggregate {
                let numeric = matches!(
                    target_data_type.as_deref(),
                    Some("number" | "unit_number" | "formula" | "lookup")
                );
                if a != "count" && !numeric {
                    return Err(config_error(format!(
                        "A {} rollup needs a number column on the linked table",
                        a
                    )));
                }
            }

            // Reject lookups that would make table-level lookup dependencies circular
            let existing_edges: Vec<(Uuid, String)> = sqlx::query_as(
                "SELECT item_type_id, config->>'target_item_type_id' FROM field_definitions WHERE data_type = 'lookup'",
            )
            .fetch_all(&mut **tx)
            .await?;
            let mut edges: Vec<(Uuid, Uuid)> = existing_edges
                .into_iter()
                .filter_map(|(src, tgt)| Uuid::parse_str(&tgt).ok().map(|t| (src, t)))
                .collect();
            edges.push((item_type_id, target_type_id));
            if lookup_graph_has_cycle(&edges) {
                return Err(config_error(
                    "This lookup would create a circular dependency between tables".to_string(),
                ));
            }

            let mut out = serde_json::json!({
                "link_field_key": link_field_key,
                "target_field_key": target_field_key,
                "target_item_type_id": target_type_id.to_string()
            });
            if let Some(a) = aggregate {
                out["aggregate"] = Value::String(a);
            }
            Ok(out)
        }
        _ => Err(AppError::field("data_type", "Invalid data type")),
    }
}

fn config_error(msg: String) -> AppError {
    AppError::field("config", msg)
}

/// True if the directed table-level lookup dependency graph contains a cycle
fn lookup_graph_has_cycle(edges: &[(Uuid, Uuid)]) -> bool {
    let mut graph = petgraph::graphmap::DiGraphMap::<Uuid, ()>::new();
    for (src, tgt) in edges {
        graph.add_edge(*src, *tgt, ());
    }
    petgraph::algo::is_cyclic_directed(&graph)
}

/// Validate properties against field definitions
pub fn validate_properties(
    properties: &Value,
    fields: &[FieldDefinition],
    is_create: bool,
) -> AppResult<Value> {
    let empty_map = serde_json::Map::new();
    let obj = properties.as_object().unwrap_or(&empty_map);
    let mut errors: HashMap<String, String> = HashMap::new();
    let mut result = serde_json::Map::new();

    // Build field lookup
    let field_map: HashMap<&str, &FieldDefinition> =
        fields.iter().map(|f| (f.key.as_str(), f)).collect();

    // Reserved keys that cannot appear in properties
    let reserved = [
        "id",
        "item_code",
        "revision",
        "lifecycle_state",
        "classification",
        "links",
        "lookups",
        "created_at",
        "updated_at",
    ];

    for (key, value) in obj {
        // Reject reserved keys
        if reserved.contains(&key.as_str()) {
            errors.insert(key.clone(), format!("'{}' is a reserved field", key));
            continue;
        }

        // Find field definition
        let field = match field_map.get(key.as_str()) {
            Some(f) => f,
            None => {
                errors.insert(key.clone(), format!("Unknown field '{}'", key));
                continue;
            }
        };

        // Reject record_link in properties (links travel via the links object)
        if field.data_type == "record_link" {
            errors.insert(
                key.clone(),
                "record_link values must be passed in the 'links' object".to_string(),
            );
            continue;
        }

        // Lookup values are computed from linked records
        if field.is_computed() {
            errors.insert(
                key.clone(),
                format!("{} is computed and cannot be set", field.name),
            );
            continue;
        }

        // Handle null
        if value.is_null() {
            if field.is_required && is_create {
                errors.insert(key.clone(), "Required field cannot be null".to_string());
            }
            // Don't include null in result - it clears the value
            continue;
        }

        // Validate based on type, then the column's rules
        match validate_value(value, field)
            .and_then(|v| check_range(&v, field).map(|_| v))
            .and_then(|v| check_pattern(&v, field).map(|_| v))
        {
            Ok(validated) => {
                result.insert(key.clone(), validated);
            }
            Err(msg) => {
                errors.insert(key.clone(), msg);
            }
        }
    }

    // Note: Required field check removed to allow inline row creation.
    // Users can create empty rows and fill in required fields via inline editing.

    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }

    Ok(Value::Object(result))
}

fn validate_value(value: &Value, field: &FieldDefinition) -> Result<Value, String> {
    match field.data_type.as_str() {
        "text" => value
            .as_str()
            .map(|s| Value::String(s.to_string()))
            .ok_or_else(|| "Must be a string".to_string()),
        "number" => {
            if let Some(n) = value.as_f64() {
                if n.is_finite() {
                    Ok(Value::Number(serde_json::Number::from_f64(n).unwrap()))
                } else {
                    Err("Number must be finite".to_string())
                }
            } else {
                Err("Must be a number".to_string())
            }
        }
        "boolean" => value
            .as_bool()
            .map(Value::Bool)
            .ok_or_else(|| "Must be a boolean".to_string()),
        "date" => value
            .as_str()
            .and_then(crate::dates::parse_date)
            .map(|d| Value::String(crate::dates::format_date(d)))
            .ok_or_else(|| "Must be a date (YYYY-MM-DD)".to_string()),
        "enum" => {
            let s = value
                .as_str()
                .ok_or_else(|| "Must be a string".to_string())?;
            let options = field
                .config
                .get("options")
                .and_then(|v| v.as_array())
                .ok_or_else(|| "Invalid field configuration".to_string())?;

            let valid = options.iter().any(|opt| opt.as_str() == Some(s));
            if valid {
                Ok(Value::String(s.to_string()))
            } else {
                let opts: Vec<&str> = options.iter().filter_map(|v| v.as_str()).collect();
                Err(format!("Must be one of: {}", opts.join(", ")))
            }
        }
        "unit_number" => {
            let configured_unit = field
                .config
                .get("unit")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Invalid field configuration".to_string())?;

            // Accept bare number and wrap with unit
            if let Some(n) = value.as_f64() {
                if !n.is_finite() {
                    return Err("Number must be finite".to_string());
                }
                return Ok(serde_json::json!({ "value": n, "unit": configured_unit }));
            }

            // Accept object with value and unit
            let obj = value
                .as_object()
                .ok_or_else(|| "Must be a number or {value, unit} object".to_string())?;
            let v = obj
                .get("value")
                .and_then(|v| v.as_f64())
                .ok_or_else(|| "Missing 'value' number".to_string())?;
            if !v.is_finite() {
                return Err("Number must be finite".to_string());
            }
            let unit = obj
                .get("unit")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing 'unit' string".to_string())?;
            if unit != configured_unit {
                return Err(format!("Unit must be '{}'", configured_unit));
            }

            Ok(serde_json::json!({ "value": v, "unit": unit }))
        }
        _ => Err(format!("Unknown data type: {}", field.data_type)),
    }
}
