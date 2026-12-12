//! Impact view: everything a change to one record, or one Windchill change
//! notice, reaches through links.
//!
//! A record that links to the changed record depends on it, so impact walks
//! links backwards (target to source), hop by hop: a Windchill part, then the
//! parts that refer to it, the assemblies that use those parts, the
//! requirements on those assemblies and the tests that cover them. Like the
//! relationship map, every record is its latest revision and a link pinned to
//! an older revision still counts. Read only: nothing here writes.
//!
//! A change notice starts from the Windchill records whose latest change
//! notice it is (the `change_notice` column the sync keeps), so it works
//! whether or not the change notice itself has been copied in.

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
use crate::windchill::ObjectKind;

/// Most affected records listed; past this the response says `truncated`.
pub const MAX_RECORDS: usize = 2000;
const DEFAULT_DEPTH: u32 = 6;
const MAX_DEPTH: u32 = 10;

#[derive(Debug, Deserialize)]
pub struct ImpactQuery {
    /// The changed record (any of its revisions).
    pub focus: Option<Uuid>,
    /// Or a Windchill change notice number, e.g. `CN-24001`.
    pub change_notice: Option<String>,
    /// Links to follow back from the change, 1..=10 (default 6).
    pub depth: Option<u32>,
}

/// How a record was reached: the link it holds onto a record nearer the change.
#[derive(Debug, Clone, Serialize)]
pub struct ImpactVia {
    pub link_id: Uuid,
    /// The record this one links to (one hop nearer the change).
    pub target_id: Uuid,
    pub target_code: String,
    pub field_name: String,
    pub is_suspect: bool,
    pub pinned_target_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImpactRecord {
    pub id: Uuid,
    pub item_code: String,
    pub revision: String,
    pub label: String,
    pub lifecycle_state: String,
    pub type_slug: String,
    pub type_name: String,
    pub is_external: bool,
    pub external_url: Option<String>,
    /// Links back from the change (0 = changed itself).
    pub distance: u32,
    /// The first link found back towards the change; null for changed records.
    pub via: Option<ImpactVia>,
    /// How many records nearer the change this one links to (1 = a single path).
    pub via_count: usize,
    /// Item codes from the change to this record, excluding this record.
    pub path: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ImpactTable {
    pub slug: String,
    pub name: String,
    pub icon: String,
    pub is_external: bool,
    pub count: usize,
}

#[derive(Debug, Serialize, Default)]
pub struct ImpactCounts {
    pub total: usize,
    pub released: usize,
    pub in_review: usize,
    pub draft: usize,
    /// Affected records reached over a link already flagged suspect.
    pub suspect: usize,
    /// Records at 1, 2, 3, … links from the change.
    pub by_distance: Vec<usize>,
}

#[derive(Debug, Serialize)]
pub struct ImpactSource {
    /// `record` or `change_notice`.
    pub kind: &'static str,
    /// The change notice number (change notices only).
    pub number: Option<String>,
    /// The picked record, or the copied-in change notice when there is one.
    pub record: Option<ImpactRecord>,
}

#[derive(Debug, Serialize)]
pub struct ImpactResponse {
    pub source: ImpactSource,
    /// Where the walk starts: the record itself, or what the change notice changed.
    pub changed: Vec<ImpactRecord>,
    /// Everything that depends on the change, nearest first.
    pub records: Vec<ImpactRecord>,
    pub tables: Vec<ImpactTable>,
    pub counts: ImpactCounts,
    pub depth: u32,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct ChangeNoticeSummary {
    pub number: String,
    /// From the copied-in change notice, when there is one.
    pub name: Option<String>,
    pub record_id: Option<Uuid>,
    /// Windchill records whose latest change notice this is.
    pub changed_count: i64,
    /// The first few of them, by number: `{ code, name }`.
    pub changed: Vec<ChangedRef>,
}

#[derive(Debug, Serialize)]
pub struct ChangedRef {
    pub code: String,
    pub name: Option<String>,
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

pub async fn get_impact(
    State(pool): State<PgPool>,
    Query(q): Query<ImpactQuery>,
) -> AppResult<Json<ImpactResponse>> {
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
    let cn_number = q
        .change_notice
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut tables = TableCache::default();

    // Work out the source and the records the walk starts from
    let (kind, number, source_item, start_items): (_, _, Option<Item>, Vec<Item>) =
        match (q.focus, cn_number) {
            (Some(_), Some(_)) => {
                return Err(AppError::BadRequest(
                    "Give either focus or change_notice, not both".to_string(),
                ))
            }
            (None, None) => {
                return Err(AppError::BadRequest(
                    "focus or change_notice is required".to_string(),
                ))
            }
            (Some(id), None) => {
                let item = latest_of(&pool, id)
                    .await?
                    .ok_or_else(|| AppError::NotFound("Record not found".to_string()))?;
                let (item_type, _) = tables.get(&pool, item.item_type_id).await?;
                if item_type.external_source.as_deref() == Some(ObjectKind::ChangeNotice.source()) {
                    let number = item.item_code.clone();
                    let changed = changed_by_notice(&pool, &number).await?;
                    ("change_notice", Some(number), Some(item), changed)
                } else {
                    ("record", None, Some(item.clone()), vec![item])
                }
            }
            (None, Some(number)) => {
                let notice = sqlx::query_as::<_, Item>(&format!(
                    "SELECT {} FROM items i WHERE i.is_latest AND upper(i.item_code) = upper($1)
                       AND i.item_type_id IN
                           (SELECT id FROM item_types WHERE external_source = $2)",
                    prefixed_item_columns("i")
                ))
                .bind(number)
                .bind(ObjectKind::ChangeNotice.source())
                .fetch_optional(&pool)
                .await?;
                let changed = changed_by_notice(&pool, number).await?;
                if notice.is_none() && changed.is_empty() {
                    return Err(AppError::NotFound(format!(
                        "No records refer to change notice {}",
                        number
                    )));
                }
                // Spelled as Windchill spells it, not as typed
                let number = notice
                    .as_ref()
                    .map(|n| n.item_code.clone())
                    .or_else(|| {
                        changed.first().and_then(|c| {
                            c.properties
                                .get("change_notice")
                                .and_then(|v| v.as_str())
                                .map(|s| s.trim().to_string())
                        })
                    })
                    .unwrap_or_else(|| number.to_string());
                ("change_notice", Some(number), notice, changed)
            }
        };

    // Every link between latest revisions, the target moved onto its record's latest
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
    let mut inbound: HashMap<Uuid, Vec<&EdgeRow>> = HashMap::new();
    let mut outbound: HashMap<Uuid, Vec<&EdgeRow>> = HashMap::new();
    for e in &edge_rows {
        inbound.entry(e.target).or_default().push(e);
        outbound.entry(e.source).or_default().push(e);
    }

    // Walk back from the change, breadth first, so each record gets its shortest path
    let start_ids: Vec<Uuid> = start_items.iter().map(|i| i.id).collect();
    let mut dist: HashMap<Uuid, u32> = start_ids.iter().map(|id| (*id, 0)).collect();
    let mut first_via: HashMap<Uuid, &EdgeRow> = HashMap::new();
    let mut order: Vec<Uuid> = Vec::new();
    let mut queue: VecDeque<Uuid> = start_ids.iter().copied().collect();
    while let Some(id) = queue.pop_front() {
        let d = dist[&id];
        if d == depth {
            continue;
        }
        for e in inbound.get(&id).into_iter().flatten() {
            if let std::collections::hash_map::Entry::Vacant(slot) = dist.entry(e.source) {
                slot.insert(d + 1);
                first_via.insert(e.source, e);
                order.push(e.source);
                queue.push_back(e.source);
            }
        }
    }
    let truncated = order.len() > MAX_RECORDS;
    order.truncate(MAX_RECORDS);

    let affected = if order.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as::<_, Item>(&format!(
            "SELECT {} FROM items WHERE id = ANY($1)",
            ITEM_COLUMNS
        ))
        .bind(&order)
        .fetch_all(&pool)
        .await?
    };
    let codes: HashMap<Uuid, String> = start_items
        .iter()
        .chain(affected.iter())
        .map(|i| (i.id, i.item_code.clone()))
        .collect();
    let listed: HashSet<Uuid> = codes.keys().copied().collect();

    let mut changed = Vec::with_capacity(start_items.len());
    for item in &start_items {
        changed.push(to_record(&pool, &mut tables, item, 0, None, 0, Vec::new()).await?);
    }

    let mut by_id: HashMap<Uuid, Item> = affected.into_iter().map(|i| (i.id, i)).collect();
    let mut records = Vec::with_capacity(order.len());
    let mut paths: HashMap<Uuid, Vec<String>> =
        start_ids.iter().map(|id| (*id, Vec::new())).collect();
    for id in &order {
        let Some(item) = by_id.remove(id) else {
            continue;
        };
        let d = dist[id];
        let edge = first_via[id];
        let (_, fields) = tables.get(&pool, item.item_type_id).await?;
        let field_name = fields
            .iter()
            .find(|f| f.key == edge.source_field_key)
            .map(|f| f.name.clone())
            .unwrap_or_else(|| edge.source_field_key.clone());
        let mut path = paths.get(&edge.target).cloned().unwrap_or_default();
        path.push(codes.get(&edge.target).cloned().unwrap_or_default());
        paths.insert(*id, path.clone());
        // Distinct records one hop nearer the change that this record links to
        let via_count = outbound
            .get(id)
            .into_iter()
            .flatten()
            .filter(|e| listed.contains(&e.target))
            .filter(|e| dist.get(&e.target) == Some(&(d - 1)))
            .map(|e| e.target)
            .collect::<HashSet<_>>()
            .len();
        let via = ImpactVia {
            link_id: edge.id,
            target_id: edge.target,
            target_code: codes.get(&edge.target).cloned().unwrap_or_default(),
            field_name,
            is_suspect: edge.is_suspect,
            pinned_target_revision: edge.pinned_target_revision.clone(),
        };
        records.push(to_record(&pool, &mut tables, &item, d, Some(via), via_count, path).await?);
    }

    // Nearest first, then by table and ID, so the list reads hop by hop
    records.sort_by(|a, b| {
        (a.distance, &a.type_name, &a.item_code).cmp(&(b.distance, &b.type_name, &b.item_code))
    });

    let mut counts = ImpactCounts {
        total: records.len(),
        ..Default::default()
    };
    let mut table_counts: HashMap<String, usize> = HashMap::new();
    for r in &records {
        match r.lifecycle_state.as_str() {
            LIFECYCLE_RELEASED => counts.released += 1,
            LIFECYCLE_IN_REVIEW => counts.in_review += 1,
            LIFECYCLE_DRAFT => counts.draft += 1,
            _ => {}
        }
        if r.via.as_ref().is_some_and(|v| v.is_suspect) {
            counts.suspect += 1;
        }
        let i = r.distance as usize - 1;
        if counts.by_distance.len() <= i {
            counts.by_distance.resize(i + 1, 0);
        }
        counts.by_distance[i] += 1;
        *table_counts.entry(r.type_slug.clone()).or_default() += 1;
    }

    let mut impact_tables = Vec::new();
    let mut seen = HashSet::new();
    for r in &records {
        if seen.insert(r.type_slug.clone()) {
            impact_tables.push(ImpactTable {
                slug: r.type_slug.clone(),
                name: r.type_name.clone(),
                icon: String::new(),
                is_external: r.is_external,
                count: table_counts[&r.type_slug],
            });
        }
    }
    let icons: HashMap<String, String> =
        sqlx::query_as::<_, (String, String)>("SELECT slug, icon FROM item_types")
            .fetch_all(&pool)
            .await?
            .into_iter()
            .collect();
    for t in &mut impact_tables {
        t.icon = icons.get(&t.slug).cloned().unwrap_or_default();
    }

    let source_record = match source_item {
        Some(item) => Some(to_record(&pool, &mut tables, &item, 0, None, 0, Vec::new()).await?),
        None => None,
    };

    Ok(Json(ImpactResponse {
        source: ImpactSource {
            kind,
            number,
            record: source_record,
        },
        changed,
        records,
        tables: impact_tables,
        counts,
        depth,
        truncated,
    }))
}

/// Change notices the Windchill copies refer to, newest number first.
pub async fn list_change_notices(
    State(pool): State<PgPool>,
) -> AppResult<Json<Vec<ChangeNoticeSummary>>> {
    type Row = (
        String,
        Option<String>,
        Option<Uuid>,
        i64,
        Vec<String>,
        Vec<String>,
    );
    let rows = sqlx::query_as::<_, Row>(
        r#"WITH referred AS (
               SELECT upper(trim(i.properties->>'change_notice')) AS number, count(*) AS n,
                      (array_agg(i.item_code ORDER BY i.item_code))[1:3] AS codes,
                      (array_agg(coalesce(i.properties->>'name', '')
                                 ORDER BY i.item_code))[1:3] AS names
               FROM items i JOIN item_types t ON t.id = i.item_type_id
               WHERE i.is_latest AND t.is_external
                 AND coalesce(trim(i.properties->>'change_notice'), '') <> ''
               GROUP BY 1
           ),
           copied AS (
               SELECT upper(i.item_code) AS number, i.item_code, i.id,
                      i.properties->>'name' AS name
               FROM items i JOIN item_types t ON t.id = i.item_type_id
               WHERE i.is_latest AND t.external_source = $1
           )
           SELECT coalesce(c.item_code, r.number) AS number, c.name, c.id,
                  coalesce(r.n, 0) AS changed_count,
                  coalesce(r.codes, '{}') AS codes, coalesce(r.names, '{}') AS names
           FROM referred r FULL JOIN copied c ON c.number = r.number
           ORDER BY 1 DESC"#,
    )
    .bind(ObjectKind::ChangeNotice.source())
    .fetch_all(&pool)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(
                |(number, name, record_id, changed_count, codes, names)| ChangeNoticeSummary {
                    number,
                    name,
                    record_id,
                    changed_count,
                    changed: codes
                        .into_iter()
                        .zip(names)
                        .map(|(code, name)| ChangedRef {
                            code,
                            name: Some(name).filter(|n| !n.is_empty()),
                        })
                        .collect(),
                },
            )
            .collect(),
    ))
}

/// The latest revision of the record `id` belongs to.
async fn latest_of(pool: &PgPool, id: Uuid) -> AppResult<Option<Item>> {
    Ok(sqlx::query_as::<_, Item>(&format!(
        "SELECT {} FROM items i
         JOIN items l ON l.item_type_id = i.item_type_id AND l.item_code = i.item_code
                     AND l.is_latest
         WHERE i.id = $1 AND l.is_latest
         LIMIT 1",
        prefixed_item_columns("l")
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

/// Windchill records (latest copies) whose latest change notice is `number`.
async fn changed_by_notice(pool: &PgPool, number: &str) -> AppResult<Vec<Item>> {
    Ok(sqlx::query_as::<_, Item>(&format!(
        "SELECT {} FROM items i JOIN item_types t ON t.id = i.item_type_id
         WHERE i.is_latest AND t.is_external
           AND upper(trim(i.properties->>'change_notice')) = upper(trim($1))
         ORDER BY t.name, i.item_code",
        prefixed_item_columns("i")
    ))
    .bind(number)
    .fetch_all(pool)
    .await?)
}

fn prefixed_item_columns(alias: &str) -> String {
    ITEM_COLUMNS
        .split(',')
        .map(|c| format!("{}.{}", alias, c.trim()))
        .collect::<Vec<_>>()
        .join(", ")
}

async fn to_record(
    pool: &PgPool,
    tables: &mut TableCache,
    item: &Item,
    distance: u32,
    via: Option<ImpactVia>,
    via_count: usize,
    path: Vec<String>,
) -> AppResult<ImpactRecord> {
    let (item_type, fields) = tables.get(pool, item.item_type_id).await?;
    Ok(ImpactRecord {
        id: item.id,
        item_code: item.item_code.clone(),
        revision: item.revision.clone(),
        label: get_item_label(item, fields, item_type),
        lifecycle_state: item.lifecycle_state.clone(),
        type_slug: item_type.slug.clone(),
        type_name: item_type.name.clone(),
        is_external: item_type.is_external,
        external_url: item.external_url.clone(),
        distance,
        via,
        via_count,
        path,
    })
}
