use axum::{
    extract::{Path, State},
    Json,
};
use sqlx::PgPool;
use std::collections::HashMap;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::models::*;

use super::hydrate::{get_fields_for_type, get_item_label};

pub async fn get_item_graph(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<ItemGraph>> {
    let item = sqlx::query_as::<_, Item>(
        r#"SELECT id, item_type_id, item_code, revision, is_latest,
                  external_id, external_url, properties, search_text,
                  created_by, created_at, updated_at, lifecycle_state, classification
           FROM items WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Item not found".to_string()))?;

    // Get outbound links
    let outbound_links = sqlx::query_as::<_, ItemLink>(
        r#"SELECT id, source_item_id, source_field_key, target_item_id,
                  pinned_target_revision, is_suspect, metadata, created_at, position
           FROM item_links WHERE source_item_id = $1 ORDER BY source_field_key, position"#,
    )
    .bind(id)
    .fetch_all(&pool)
    .await?;

    let mut outbound = Vec::new();
    for link in outbound_links {
        let target = sqlx::query_as::<_, Item>(
            r#"SELECT id, item_type_id, item_code, revision, is_latest,
                      external_id, external_url, properties, search_text,
                      created_by, created_at, updated_at, lifecycle_state, classification
               FROM items WHERE id = $1"#,
        )
        .bind(link.target_item_id)
        .fetch_one(&pool)
        .await?;

        let target_type = sqlx::query_as::<_, ItemType>(
            r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                      next_item_number, is_external, external_source, created_at, id_mode
               FROM item_types WHERE id = $1"#,
        )
        .bind(target.item_type_id)
        .fetch_one(&pool)
        .await?;

        let target_fields = get_fields_for_type(&pool, target_type.id).await?;
        let target_label = get_item_label(&target, &target_fields, &target_type);

        outbound.push(HydratedLink {
            link_id: link.id,
            target_id: target.id,
            target_item_code: target.item_code,
            target_revision: target.revision,
            target_label,
            display_value: serde_json::Value::Null,
            target_type_slug: target_type.slug,
            is_suspect: link.is_suspect,
            pinned_target_revision: link.pinned_target_revision,
        });
    }

    // Get inbound links (to any revision of this item_code)
    let all_revisions = sqlx::query_scalar::<_, Uuid>(
        r#"SELECT id FROM items WHERE item_type_id = $1 AND item_code = $2"#,
    )
    .bind(item.item_type_id)
    .bind(&item.item_code)
    .fetch_all(&pool)
    .await?;

    let mut inbound_by_type: HashMap<Uuid, Vec<InboundLink>> = HashMap::new();
    let mut type_info: HashMap<Uuid, ItemTypeInfo> = HashMap::new();

    for rev_id in all_revisions {
        let inbound_links = sqlx::query_as::<_, ItemLink>(
            r#"SELECT id, source_item_id, source_field_key, target_item_id,
                      pinned_target_revision, is_suspect, metadata, created_at, position
               FROM item_links WHERE target_item_id = $1"#,
        )
        .bind(rev_id)
        .fetch_all(&pool)
        .await?;

        for link in inbound_links {
            let source = sqlx::query_as::<_, Item>(
                r#"SELECT id, item_type_id, item_code, revision, is_latest,
                          external_id, external_url, properties, search_text,
                          created_by, created_at, updated_at, lifecycle_state, classification
                   FROM items WHERE id = $1"#,
            )
            .bind(link.source_item_id)
            .fetch_one(&pool)
            .await?;

            let source_type = sqlx::query_as::<_, ItemType>(
                r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                          next_item_number, is_external, external_source, created_at, id_mode
                   FROM item_types WHERE id = $1"#,
            )
            .bind(source.item_type_id)
            .fetch_one(&pool)
            .await?;

            let source_fields = get_fields_for_type(&pool, source_type.id).await?;
            let source_label = get_item_label(&source, &source_fields, &source_type);

            type_info.entry(source_type.id).or_insert(ItemTypeInfo {
                name: source_type.name,
                slug: source_type.slug,
                icon: source_type.icon,
            });

            inbound_by_type
                .entry(source.item_type_id)
                .or_default()
                .push(InboundLink {
                    link_id: link.id,
                    source_id: source.id,
                    source_item_code: source.item_code,
                    source_revision: source.revision,
                    source_label,
                    source_field_key: link.source_field_key,
                    is_suspect: link.is_suspect,
                    pinned_target_revision: link.pinned_target_revision,
                });
        }
    }

    let inbound: Vec<InboundLinkGroup> = inbound_by_type
        .into_iter()
        .map(|(type_id, items)| InboundLinkGroup {
            item_type: type_info.get(&type_id).cloned().unwrap(),
            items,
        })
        .collect();

    Ok(Json(ItemGraph { outbound, inbound }))
}
