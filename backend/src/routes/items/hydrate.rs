//! Shared loaders and the item hydration used by every items handler.

use sqlx::PgPool;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::graph_engine;
use crate::models::*;

pub(crate) async fn load_item_for_update(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> AppResult<Item> {
    sqlx::query_as::<_, Item>(&format!(
        "SELECT {} FROM items WHERE id = $1 FOR UPDATE",
        ITEM_COLUMNS
    ))
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::NotFound("Record not found".to_string()))
}

pub(crate) async fn load_item_type(pool: &PgPool, item_type_id: Uuid) -> AppResult<ItemType> {
    Ok(sqlx::query_as::<_, ItemType>(&format!(
        "SELECT {} FROM item_types WHERE id = $1",
        ITEM_TYPE_COLUMNS
    ))
    .bind(item_type_id)
    .fetch_one(pool)
    .await?)
}

/// Tables and their fields, loaded once per request however many linked
/// records belong to them.
#[derive(Default)]
pub(crate) struct TableCache(std::collections::HashMap<Uuid, (ItemType, Vec<FieldDefinition>)>);

impl TableCache {
    pub(crate) async fn get(
        &mut self,
        pool: &PgPool,
        item_type_id: Uuid,
    ) -> AppResult<&(ItemType, Vec<FieldDefinition>)> {
        use std::collections::hash_map::Entry;
        match self.0.entry(item_type_id) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => {
                let item_type = load_item_type(pool, item_type_id).await?;
                let fields = get_fields_for_type(pool, item_type_id).await?;
                Ok(entry.insert((item_type, fields)))
            }
        }
    }
}

pub(crate) async fn fetch_hydrated(pool: &PgPool, id: Uuid) -> AppResult<HydratedItem> {
    let item =
        sqlx::query_as::<_, Item>(&format!("SELECT {} FROM items WHERE id = $1", ITEM_COLUMNS))
            .bind(id)
            .fetch_one(pool)
            .await?;
    let item_type = load_item_type(pool, item.item_type_id).await?;
    let fields = get_fields_for_type(pool, item_type.id).await?;
    hydrate_item(pool, item, &fields, &item_type).await
}

pub(crate) async fn get_item_type_by_slug(pool: &PgPool, slug: &str) -> AppResult<ItemType> {
    sqlx::query_as::<_, ItemType>(&format!(
        "SELECT {} FROM item_types WHERE slug = $1",
        ITEM_TYPE_COLUMNS
    ))
    .bind(slug)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("Table '{}' not found", slug)))
}

pub(crate) async fn get_fields_for_type(
    pool: &PgPool,
    item_type_id: Uuid,
) -> AppResult<Vec<FieldDefinition>> {
    Ok(sqlx::query_as::<_, FieldDefinition>(&format!(
        "SELECT {} FROM field_definitions WHERE item_type_id = $1 ORDER BY display_order, name",
        FIELD_COLUMNS
    ))
    .bind(item_type_id)
    .fetch_all(pool)
    .await?)
}

pub(crate) async fn hydrate_item(
    pool: &PgPool,
    item: Item,
    fields: &[FieldDefinition],
    item_type: &ItemType,
) -> AppResult<HydratedItem> {
    let label = get_item_label(&item, fields, item_type);

    // Build field lookup for display_field_key
    let field_map: std::collections::HashMap<&str, &FieldDefinition> =
        fields.iter().map(|f| (f.key.as_str(), f)).collect();

    // Get links
    let links_data = sqlx::query_as::<_, ItemLink>(&format!(
        "SELECT {} FROM item_links WHERE source_item_id = $1 ORDER BY source_field_key, position",
        LINK_COLUMNS
    ))
    .bind(item.id)
    .fetch_all(pool)
    .await?;

    let mut links = serde_json::Map::new();
    let mut tables = TableCache::default();
    for link in &links_data {
        let target =
            sqlx::query_as::<_, Item>(&format!("SELECT {} FROM items WHERE id = $1", ITEM_COLUMNS))
                .bind(link.target_item_id)
                .fetch_one(pool)
                .await?;

        let (target_type, target_fields) = tables.get(pool, target.item_type_id).await?;
        let target_label = get_item_label(&target, target_fields, target_type);

        // Get display_value based on field's display_field_key config
        let display_value = if let Some(field) = field_map.get(link.source_field_key.as_str()) {
            if let Some(display_key) = field
                .config
                .get("display_field_key")
                .and_then(|v| v.as_str())
            {
                target
                    .properties
                    .get(display_key)
                    .cloned()
                    .unwrap_or(serde_json::Value::Null)
            } else {
                serde_json::Value::Null
            }
        } else {
            serde_json::Value::Null
        };

        let hydrated = serde_json::json!({
            "link_id": link.id,
            "target_id": target.id,
            "target_item_code": target.item_code,
            "target_revision": target.revision,
            "target_label": target_label,
            "display_value": display_value,
            "target_type_slug": target_type.slug,
            "is_suspect": link.is_suspect,
            "pinned_target_revision": link.pinned_target_revision,
            // Windchill references: the object's page, and what changed there
            // when the change flagged this link suspect
            "target_external_url": target.external_url,
            "windchill_change": link.metadata.get("windchill_change").cloned().unwrap_or(serde_json::Value::Null)
        });

        // Multi-record fields hydrate to an array in link order
        let multi = field_map
            .get(link.source_field_key.as_str())
            .map(|f| graph_engine::allows_multiple(f))
            .unwrap_or(false);
        if multi {
            links
                .entry(link.source_field_key.clone())
                .or_insert_with(|| serde_json::Value::Array(Vec::new()))
                .as_array_mut()
                .expect("multi link entries are arrays")
                .push(hydrated);
        } else {
            links.insert(link.source_field_key.clone(), hydrated);
        }
    }

    let mut lookups = graph_engine::compute_lookups(pool, &item, fields, 0).await?;
    lookups.extend(crate::formula::compute_all(fields, &item.properties));
    let owner = {
        let mut conn = pool.acquire().await?;
        crate::owners::effective_owner(&mut conn, &item, item_type).await?
    };

    Ok(HydratedItem {
        id: item.id,
        item_code: item.item_code,
        revision: item.revision,
        is_latest: item.is_latest,
        lifecycle_state: item.lifecycle_state,
        classification: item.classification,
        label,
        properties: item.properties,
        links: serde_json::Value::Object(links),
        lookups: serde_json::Value::Object(lookups),
        created_at: item.created_at,
        updated_at: item.updated_at,
        external_id: item.external_id,
        external_url: item.external_url,
        owner,
    })
}

pub(crate) fn get_item_label(
    item: &Item,
    fields: &[FieldDefinition],
    item_type: &ItemType,
) -> String {
    if let Some(ref label_key) = item_type.label_field_key {
        if let Some(value) = item.properties.get(label_key) {
            if let Some(s) = value.as_str() {
                return s.to_string();
            }
        }
    }

    // Fallback to first text field
    for field in fields {
        if field.data_type == "text" {
            if let Some(value) = item.properties.get(&field.key) {
                if let Some(s) = value.as_str() {
                    return s.to_string();
                }
            }
        }
    }

    // Fallback to item_code
    item.item_code.clone()
}

pub(crate) fn build_search_text(
    item_code: &str,
    revision: &str,
    properties: &serde_json::Value,
) -> String {
    let mut parts = vec![item_code.to_lowercase(), revision.to_lowercase()];

    if let Some(obj) = properties.as_object() {
        for value in obj.values() {
            match value {
                serde_json::Value::String(s) => parts.push(s.to_lowercase()),
                serde_json::Value::Number(n) => parts.push(n.to_string()),
                serde_json::Value::Object(o) => {
                    // unit_number
                    if let Some(v) = o.get("value") {
                        parts.push(v.to_string());
                    }
                    if let Some(u) = o.get("unit") {
                        if let Some(s) = u.as_str() {
                            parts.push(s.to_lowercase());
                        }
                    }
                }
                _ => {}
            }
        }
    }

    parts.join(" ")
}
