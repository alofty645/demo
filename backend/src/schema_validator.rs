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
    match data_type {
        "text" | "number" | "boolean" => {
            // No config needed
            Ok(Value::Object(serde_json::Map::new()))
        }
        "enum" => {
            let options = config
                .get("options")
                .and_then(|v| v.as_array())
                .ok_or_else(|| {
                    AppError::Validation(
                        [(
                            "config".to_string(),
                            "Enum requires 'options' array".to_string(),
                        )]
                        .into_iter()
                        .collect(),
                    )
                })?;

            if options.is_empty() {
                return Err(AppError::Validation(
                    [(
                        "config".to_string(),
                        "Enum options cannot be empty".to_string(),
                    )]
                    .into_iter()
                    .collect(),
                ));
            }

            // Validate all options are unique strings
            let mut seen = std::collections::HashSet::new();
            for opt in options {
                let s = opt.as_str().ok_or_else(|| {
                    AppError::Validation(
                        [(
                            "config".to_string(),
                            "Enum options must be strings".to_string(),
                        )]
                        .into_iter()
                        .collect(),
                    )
                })?;
                if !seen.insert(s) {
                    return Err(AppError::Validation(
                        [(
                            "config".to_string(),
                            format!("Duplicate enum option: {}", s),
                        )]
                        .into_iter()
                        .collect(),
                    ));
                }
            }

            Ok(serde_json::json!({ "options": options }))
        }
        "unit_number" => {
            let unit = config.get("unit").and_then(|v| v.as_str()).ok_or_else(|| {
                AppError::Validation(
                    [(
                        "config".to_string(),
                        "unit_number requires 'unit' string".to_string(),
                    )]
                    .into_iter()
                    .collect(),
                )
            })?;

            Ok(serde_json::json!({ "unit": unit }))
        }
        "record_link" => {
            let target_type_id = config
                .get("target_item_type_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    AppError::Validation(
                        [(
                            "config".to_string(),
                            "record_link requires 'target_item_type_id'".to_string(),
                        )]
                        .into_iter()
                        .collect(),
                    )
                })?;

            let target_uuid = Uuid::parse_str(target_type_id).map_err(|_| {
                AppError::Validation(
                    [(
                        "config".to_string(),
                        "Invalid target_item_type_id UUID".to_string(),
                    )]
                    .into_iter()
                    .collect(),
                )
            })?;

            // Verify target type exists
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM item_types WHERE id = $1)")
                    .bind(target_uuid)
                    .fetch_one(&mut **tx)
                    .await?;

            if !exists {
                return Err(AppError::Validation(
                    [(
                        "config".to_string(),
                        "Target item type does not exist".to_string(),
                    )]
                    .into_iter()
                    .collect(),
                ));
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

            Ok(serde_json::json!({
                "link_field_key": link_field_key,
                "target_field_key": target_field_key,
                "target_item_type_id": target_type_id.to_string()
            }))
        }
        _ => Err(AppError::Validation(
            [("data_type".to_string(), "Invalid data type".to_string())]
                .into_iter()
                .collect(),
        )),
    }
}

fn config_error(msg: String) -> AppError {
    AppError::Validation([("config".to_string(), msg)].into_iter().collect())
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
        if field.data_type == "lookup" {
            errors.insert(
                key.clone(),
                "Lookup fields are computed and cannot be set".to_string(),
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

        // Validate based on type
        match validate_value(value, field) {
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
