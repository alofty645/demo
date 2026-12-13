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

    // Matching latest revisions with their table, in one query
    #[derive(sqlx::FromRow)]
    struct SearchRow {
        id: uuid::Uuid,
        item_code: String,
        revision: String,
        label: Option<String>,
        type_name: String,
        type_slug: String,
        type_icon: String,
    }

    let rows = sqlx::query_as::<_, SearchRow>(
        r#"SELECT i.id, i.item_code, i.revision,
                  CASE WHEN jsonb_typeof(i.properties->t.label_field_key) = 'string'
                       THEN i.properties->>t.label_field_key END AS label,
                  t.name AS type_name, t.slug AS type_slug, t.icon AS type_icon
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

    let results = rows
        .into_iter()
        .map(|r| SearchResult {
            label: r.label.unwrap_or_else(|| r.item_code.clone()),
            id: r.id,
            item_code: r.item_code,
            revision: r.revision,
            item_type: ItemTypeInfo {
                name: r.type_name,
                slug: r.type_slug,
                icon: r.type_icon,
            },
        })
        .collect();

    Ok(Json(results))
}
