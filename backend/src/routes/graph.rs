//! Relationship map: records as nodes, links as edges, across every table.
//!
//! A node is a record at its latest revision. A link is drawn from the
//! source's latest revision to whichever record its target revision belongs
//! to, so a link pinned to an older Released revision still lands on the
//! part. Read only: nothing here writes.

use axum::{
    extract::{Query, State},
    Json,
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet, VecDeque};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::routes::items::hydrate::{get_item_label, TableCache};

/// Most records the map will draw; past this the response says `truncated`.
pub const MAX_NODES: usize = 600;
const DEFAULT_DEPTH: u32 = 2;
const MAX_DEPTH: u32 = 6;

#[derive(Debug, Deserialize)]
pub struct GraphQuery {
    /// Centre the map on this record (any of its revisions); omit for everything.
    pub focus: Option<Uuid>,
    /// Hops out from `focus`, 1..=6 (default 2).
    pub depth: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct GraphTable {
    pub slug: String,
    pub name: String,
    pub icon: String,
    pub record_count: usize,
}

#[derive(Debug, Serialize)]
pub struct GraphNode {
    pub id: Uuid,
    pub item_code: String,
    pub revision: String,
    pub label: String,
    pub lifecycle_state: String,
    pub type_slug: String,
    /// Hops from the focus record (0 = the focus); null for the whole map.
    pub distance: Option<u32>,
    pub suspect_links: usize,
}

#[derive(Debug, Serialize)]
pub struct GraphEdge {
    pub id: Uuid,
    pub source: Uuid,
    pub target: Uuid,
    pub field_key: String,
    pub field_name: String,
    pub is_suspect: bool,
    pub pinned_target_revision: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct GraphResponse {
    pub focus: Option<Uuid>,
    pub depth: Option<u32>,
    pub tables: Vec<GraphTable>,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub suspect_count: usize,
    pub truncated: bool,
}

#[derive(sqlx::FromRow)]
struct EdgeRow {
    id: Uuid,
    source: Uuid,
    target: Uuid,
    source_field_key: String,
    is_suspect: bool,
    pinned_target_revision: Option<String>,
}

pub async fn get_graph(
    State(pool): State<PgPool>,
    Query(q): Query<GraphQuery>,
) -> AppResult<Json<GraphResponse>> {
    let depth = match q.depth {
        Some(d) if !(1..=MAX_DEPTH).contains(&d) => {
            return Err(AppError::BadRequest(format!(
                "depth must be between 1 and {}",
                MAX_DEPTH
            )))
        }
        Some(d) => d,
        None => DEFAULT_DEPTH,
    };

    // Every link between latest revisions, with the target moved onto the
    // latest revision of its record.
    let edge_rows = sqlx::query_as::<_, EdgeRow>(
        r#"SELECT l.id, l.source_item_id AS source, tl.id AS target, l.source_field_key,
                  l.is_suspect, l.pinned_target_revision
           FROM item_links l
           JOIN items s ON s.id = l.source_item_id AND s.is_latest
           JOIN items t ON t.id = l.target_item_id
           JOIN items tl ON tl.item_type_id = t.item_type_id
                        AND tl.item_code = t.item_code AND tl.is_latest
           ORDER BY s.item_code, l.source_field_key, l.position"#,
    )
    .fetch_all(&pool)
    .await?;

    // Which records are on the map
    let (focus, selected): (Option<Uuid>, Option<HashMap<Uuid, u32>>) = match q.focus {
        None => (None, None),
        Some(id) => {
            let latest = sqlx::query_scalar::<_, Uuid>(
                r#"SELECT l.id FROM items i
                   JOIN items l ON l.item_type_id = i.item_type_id
                               AND l.item_code = i.item_code AND l.is_latest
                   WHERE i.id = $1"#,
            )
            .bind(id)
            .fetch_optional(&pool)
            .await?
            .ok_or_else(|| AppError::NotFound("Record not found".to_string()))?;
            (Some(latest), Some(neighbourhood(latest, depth, &edge_rows)))
        }
    };

    let mut items = match &selected {
        None => {
            sqlx::query_as::<_, Item>(&format!(
                "SELECT {} FROM items WHERE is_latest ORDER BY item_type_id, item_code",
                ITEM_COLUMNS
            ))
            .fetch_all(&pool)
            .await?
        }
        Some(ids) => {
            let ids: Vec<Uuid> = ids.keys().copied().collect();
            sqlx::query_as::<_, Item>(&format!(
                "SELECT {} FROM items WHERE id = ANY($1) ORDER BY item_type_id, item_code",
                ITEM_COLUMNS
            ))
            .bind(&ids)
            .fetch_all(&pool)
            .await?
        }
    };

    let mut truncated = false;
    if items.len() > MAX_NODES {
        truncated = true;
        // Keep the closest records to the focus; for the whole map, the first ones
        if let Some(dist) = &selected {
            items.sort_by_key(|i| dist.get(&i.id).copied().unwrap_or(u32::MAX));
        }
        items.truncate(MAX_NODES);
    }
    let on_map: HashSet<Uuid> = items.iter().map(|i| i.id).collect();

    let mut tables = TableCache::default();
    let mut field_names: HashMap<(Uuid, String), String> = HashMap::new();
    let mut table_order: Vec<Uuid> = Vec::new();
    let mut table_counts: HashMap<Uuid, usize> = HashMap::new();
    let mut type_of: HashMap<Uuid, Uuid> = HashMap::new();
    let mut nodes = Vec::with_capacity(items.len());
    for item in &items {
        let (item_type, fields) = tables.get(&pool, item.item_type_id).await?;
        if !table_counts.contains_key(&item_type.id) {
            table_order.push(item_type.id);
            for f in fields {
                field_names.insert((item_type.id, f.key.clone()), f.name.clone());
            }
        }
        *table_counts.entry(item_type.id).or_default() += 1;
        type_of.insert(item.id, item_type.id);
        nodes.push(GraphNode {
            id: item.id,
            item_code: item.item_code.clone(),
            revision: item.revision.clone(),
            label: get_item_label(item, fields, item_type),
            lifecycle_state: item.lifecycle_state.clone(),
            type_slug: item_type.slug.clone(),
            distance: selected.as_ref().and_then(|d| d.get(&item.id).copied()),
            suspect_links: 0,
        });
    }

    let edges: Vec<GraphEdge> = edge_rows
        .into_iter()
        .filter(|e| on_map.contains(&e.source) && on_map.contains(&e.target))
        .map(|e| {
            let type_id = type_of[&e.source];
            let field_name = field_names
                .get(&(type_id, e.source_field_key.clone()))
                .cloned()
                .unwrap_or_else(|| e.source_field_key.clone());
            GraphEdge {
                id: e.id,
                source: e.source,
                target: e.target,
                field_key: e.source_field_key,
                field_name,
                is_suspect: e.is_suspect,
                pinned_target_revision: e.pinned_target_revision,
            }
        })
        .collect();

    let mut suspects_by_node: HashMap<Uuid, usize> = HashMap::new();
    for e in edges.iter().filter(|e| e.is_suspect) {
        *suspects_by_node.entry(e.source).or_default() += 1;
        *suspects_by_node.entry(e.target).or_default() += 1;
    }
    for n in &mut nodes {
        n.suspect_links = suspects_by_node.get(&n.id).copied().unwrap_or(0);
    }

    // Tables by name, like the sidebar
    let mut graph_tables = Vec::with_capacity(table_order.len());
    for id in &table_order {
        let (t, _) = tables.get(&pool, *id).await?;
        graph_tables.push(GraphTable {
            slug: t.slug.clone(),
            name: t.name.clone(),
            icon: t.icon.clone(),
            record_count: table_counts[id],
        });
    }
    graph_tables.sort_by(|a, b| a.name.cmp(&b.name));

    let suspect_count = edges.iter().filter(|e| e.is_suspect).count();
    Ok(Json(GraphResponse {
        focus,
        depth: focus.map(|_| depth),
        tables: graph_tables,
        nodes,
        edges,
        suspect_count,
        truncated,
    }))
}

/// Records within `depth` hops of `start`, following links both ways.
fn neighbourhood(start: Uuid, depth: u32, edges: &[EdgeRow]) -> HashMap<Uuid, u32> {
    let mut adjacent: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for e in edges {
        adjacent.entry(e.source).or_default().push(e.target);
        adjacent.entry(e.target).or_default().push(e.source);
    }
    let mut dist = HashMap::from([(start, 0)]);
    let mut queue = VecDeque::from([start]);
    while let Some(id) = queue.pop_front() {
        let d = dist[&id];
        if d == depth {
            continue;
        }
        for next in adjacent.get(&id).into_iter().flatten() {
            if !dist.contains_key(next) {
                dist.insert(*next, d + 1);
                queue.push_back(*next);
            }
        }
    }
    dist
}
