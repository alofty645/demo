use axum::{
    extract::{Query, State},
    Json,
};
use sqlx::PgPool;

use crate::error::AppResult;
use crate::models::*;

pub async fn search(
    State(pool): State<PgPool>,
    Query(params): Query<SearchQuery>,
) -> AppResult<Json<Vec<SearchResult>>> {
    // Without a table filter, short queries match too much to be useful.
    // With one (the link picker), an empty query lists the table's records.
    let q = params.q.trim();
    if params.item_type.is_none() && q.len() < 2 {
        return Ok(Json(Vec::new()));
    }

    let limit = params.limit.unwrap_or(20).min(100);

    // Escape special characters for ILIKE
    let query = q
        .to_lowercase()
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let pattern = format!("%{}%", query);

    // Search for items matching the pattern in search_text
    #[derive(sqlx::FromRow)]
    struct SearchRow {
        id: uuid::Uuid,
        item_type_id: uuid::Uuid,
        item_code: String,
        revision: String,
        properties: serde_json::Value,
    }

    let items = sqlx::query_as::<_, SearchRow>(
        r#"SELECT i.id, i.item_type_id, i.item_code, i.revision, i.properties
           FROM items i
           JOIN item_types t ON t.id = i.item_type_id
           WHERE i.is_latest = true AND i.search_text ILIKE $1
             AND ($3::text IS NULL OR t.slug = $3)
           ORDER BY i.item_code
           LIMIT $2"#,
    )
    .bind(&pattern)
    .bind(limit)
    .bind(params.item_type.as_deref())
    .fetch_all(&pool)
    .await?;

    let mut results = Vec::new();
    for item in items {
        let item_type = sqlx::query_as::<_, ItemType>(
            r#"SELECT id, name, slug, code_prefix, description, icon, label_field_key,
                      next_item_number, is_external, external_source, created_at, id_mode
               FROM item_types WHERE id = $1"#,
        )
        .bind(item.item_type_id)
        .fetch_one(&pool)
        .await?;

        // Get label
        let label = if let Some(ref label_key) = item_type.label_field_key {
            item.properties
                .get(label_key)
                .and_then(|v| v.as_str())
                .unwrap_or(&item.item_code)
                .to_string()
        } else {
            item.item_code.clone()
        };

        results.push(SearchResult {
            id: item.id,
            item_code: item.item_code,
            revision: item.revision,
            label,
            item_type: ItemTypeInfo {
                name: item_type.name,
                slug: item_type.slug,
                icon: item_type.icon,
            },
        });
    }

    Ok(Json(results))
}
