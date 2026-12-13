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

/// Several records by id, hydrated together and returned in the order asked.
/// 404 if any is missing.
pub(crate) async fn fetch_hydrated_many(
    pool: &PgPool,
    ids: &[Uuid],
) -> AppResult<Vec<HydratedItem>> {
    let rows = sqlx::query_as::<_, Item>(&format!(
        "SELECT {} FROM items WHERE id = ANY($1)",
        ITEM_COLUMNS
    ))
    .bind(ids)
    .fetch_all(pool)
    .await?;
    // Hydrate table by table, then put the records back in the order asked
    let mut by_type: std::collections::HashMap<Uuid, Vec<Item>> = std::collections::HashMap::new();
    for item in rows {
        by_type.entry(item.item_type_id).or_default().push(item);
    }
    let mut hydrated: std::collections::HashMap<Uuid, HydratedItem> =
        std::collections::HashMap::new();
    for (type_id, items) in by_type {
        let item_type = load_item_type(pool, type_id).await?;
        let fields = get_fields_for_type(pool, type_id).await?;
        for h in hydrate_items(pool, items, &fields, &item_type).await? {
            hydrated.insert(h.id, h);
        }
    }
    ids.iter()
        .map(|id| {
            hydrated
                .get(id)
                .cloned()
                .ok_or_else(|| AppError::NotFound("Record not found".to_string()))
        })
        .collect()
}

pub(crate) async fn get_item_type_by_slug<'e>(
    pool: impl sqlx::PgExecutor<'e>,
    slug: &str,
) -> AppResult<ItemType> {
    sqlx::query_as::<_, ItemType>(&format!(
        "SELECT {} FROM item_types WHERE slug = $1",
        ITEM_TYPE_COLUMNS
    ))
    .bind(slug)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("Table '{}' not found", slug)))
}

pub(crate) async fn get_fields_for_type<'e>(
    pool: impl sqlx::PgExecutor<'e>,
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

/// One record with its links, lookups, calculated columns and owner.
pub(crate) async fn hydrate_item(
    pool: &PgPool,
    item: Item,
    fields: &[FieldDefinition],
    item_type: &ItemType,
) -> AppResult<HydratedItem> {
    Ok(hydrate_items(pool, vec![item], fields, item_type)
        .await?
        .pop()
        .expect("one record in, one out"))
}

/// Records of one table, hydrated together: links, link targets, lookup
/// chains and owner names are each loaded once for all of them, so the query
/// count doesn't grow with the number of records.
pub(crate) async fn hydrate_items(
    pool: &PgPool,
    items: Vec<Item>,
    fields: &[FieldDefinition],
    item_type: &ItemType,
) -> AppResult<Vec<HydratedItem>> {
    let ids: Vec<Uuid> = items.iter().map(|i| i.id).collect();
    let mut graph = graph_engine::GraphCache::default();
    graph.set_table(item_type.clone(), fields.to_vec());
    graph.add_items(items.iter().cloned());
    graph.load_links(pool, &ids).await?;
    let targets: Vec<Uuid> = ids
        .iter()
        .flat_map(|id| graph.links_of(*id).iter().map(|l| l.target_item_id))
        .collect();
    graph.load_items(pool, &targets).await?;
    graph.prefetch_lookups(pool, &ids).await?;

    // Owner names, once per distinct person or group
    let mut owner_names: std::collections::HashMap<(&'static str, Uuid), Option<String>> =
        std::collections::HashMap::new();
    {
        let mut conn = pool.acquire().await?;
        for item in &items {
            if let Some((owner, _)) = crate::owners::effective_ref(item, item_type) {
                let key = (crate::owners::kind_str(owner.kind), owner.id);
                if let std::collections::hash_map::Entry::Vacant(slot) = owner_names.entry(key) {
                    slot.insert(crate::owners::owner_name(&mut conn, owner).await?);
                }
            }
        }
    }

    let field_map: std::collections::HashMap<&str, &FieldDefinition> =
        fields.iter().map(|f| (f.key.as_str(), f)).collect();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let label = get_item_label(&item, fields, item_type);
        let links = hydrate_links(&graph, &item, &field_map)?;
        let mut lookups = graph.lookups(&item, fields, 0);
        lookups.extend(crate::formula::compute_all(fields, &item.properties));
        let owner = crate::owners::effective_ref(&item, item_type).and_then(|(owner, source)| {
            let kind = crate::owners::kind_str(owner.kind);
            owner_names
                .get(&(kind, owner.id))
                .cloned()
                .flatten()
                .map(|name| crate::owners::OwnerView {
                    kind: kind.to_string(),
                    id: owner.id,
                    name,
                    source: source.to_string(),
                })
        });

        out.push(HydratedItem {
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
        });
    }
    Ok(out)
}

/// A record's links keyed by field: an object for single-record fields, an
/// array in link order for multi-record ones.
fn hydrate_links(
    graph: &graph_engine::GraphCache,
    item: &Item,
    field_map: &std::collections::HashMap<&str, &FieldDefinition>,
) -> AppResult<serde_json::Map<String, serde_json::Value>> {
    let mut links = serde_json::Map::new();
    for link in graph.links_of(item.id) {
        let target = graph.item(link.target_item_id).ok_or_else(|| {
            AppError::Internal(anyhow::anyhow!(
                "link {} points at missing record {}",
                link.id,
                link.target_item_id
            ))
        })?;
        let target_type = graph.item_type(target.item_type_id).ok_or_else(|| {
            AppError::Internal(anyhow::anyhow!("record {} has no table", target.id))
        })?;
        let target_label = get_item_label(target, graph.fields(target.item_type_id), target_type);
        let field = field_map.get(link.source_field_key.as_str());

        // Get display_value based on field's display_field_key config
        let display_value = field
            .and_then(|f| f.config.get("display_field_key"))
            .and_then(|v| v.as_str())
            .map(|display_key| {
                target
                    .properties
                    .get(display_key)
                    .cloned()
                    .unwrap_or(serde_json::Value::Null)
            })
            .unwrap_or(serde_json::Value::Null);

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
        if field.is_some_and(|f| graph_engine::allows_multiple(f)) {
            if let serde_json::Value::Array(list) = links
                .entry(link.source_field_key.clone())
                .or_insert_with(|| serde_json::Value::Array(Vec::new()))
            {
                list.push(hydrated);
            }
        } else {
            links.insert(link.source_field_key.clone(), hydrated);
        }
    }
    Ok(links)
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
