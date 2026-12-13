//! "My work": what the acting person should look at today.
//!
//! `GET /api/my-work` → `{ counts, waiting, suspect, problems, in_progress }`
//! - `waiting`: approvals they can decide now
//! - `suspect`: records they own with suspect links
//! - `problems`: records they own that break a column rule
//! - `in_progress`: records they own in Draft or In Review
//!
//! "Own" = the record's effective owner is them or a group they are in (see
//! `owners.rs`). Only latest, non-Obsolete revisions of the app's own tables.

use std::collections::{HashMap, HashSet};

use axum::{extract::State, Json};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use super::design::DraftSummary;
use crate::actor::Actor;
use crate::data_quality::{self, ViolationKind};
use crate::error::AppResult;
use crate::models::*;
use crate::owners::{self, OwnerView};

use super::items::hydrate::{get_item_label, TableCache};

/// Most records listed per section; counts are always complete.
const SECTION_LIMIT: usize = 100;

#[derive(Debug, Serialize)]
pub struct MyWork {
    pub counts: Counts,
    pub waiting: Vec<PendingApproval>,
    /// Design changes (tables, dashboards) the person can decide now
    pub design_waiting: Vec<DraftSummary>,
    pub suspect: Vec<WorkItem>,
    pub problems: Vec<WorkItem>,
    pub in_progress: Vec<WorkItem>,
}

#[derive(Debug, Serialize)]
pub struct Counts {
    pub waiting: usize,
    pub design_waiting: usize,
    pub suspect: usize,
    pub problems: usize,
    pub in_progress: usize,
    pub owned: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkItem {
    pub id: Uuid,
    pub item_code: String,
    pub revision: String,
    pub label: String,
    pub lifecycle_state: String,
    pub type_slug: String,
    pub type_name: String,
    pub type_icon: String,
    pub owner: Option<OwnerView>,
    pub updated_at: DateTime<Utc>,
    pub suspect_links: i64,
    /// Rule problems on the record: `{ field_key, field_name, kind }`
    pub problems: Vec<WorkProblem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkProblem {
    pub field_key: String,
    pub field_name: String,
    /// missing_required | duplicate | out_of_range | pattern_mismatch | obsolete_link
    pub kind: &'static str,
}

fn kind_key(kind: ViolationKind) -> &'static str {
    match kind {
        ViolationKind::MissingRequired => "missing_required",
        ViolationKind::Duplicate => "duplicate",
        ViolationKind::OutOfRange => "out_of_range",
        ViolationKind::PatternMismatch => "pattern_mismatch",
        ViolationKind::ObsoleteLink => "obsolete_link",
    }
}

#[derive(sqlx::FromRow)]
struct OwnedRow {
    #[sqlx(flatten)]
    item: Item,
    suspect_links: i64,
}

pub async fn my_work(State(pool): State<PgPool>, actor: Actor) -> AppResult<Json<MyWork>> {
    let mut conn = pool.acquire().await?;
    let groups = owners::user_group_ids(&mut conn, actor.id).await?;

    let columns = ITEM_COLUMNS
        .split(',')
        .map(|c| format!("i.{}", c.trim()))
        .collect::<Vec<_>>()
        .join(", ");
    let rows = sqlx::query_as::<_, OwnedRow>(&format!(
        r#"SELECT {columns},
                  (SELECT COUNT(*) FROM item_links l
                   WHERE l.source_item_id = i.id AND l.is_suspect) AS suspect_links
           FROM items i JOIN item_types t ON t.id = i.item_type_id
           WHERE i.is_latest AND i.lifecycle_state <> 'Obsolete' AND NOT t.is_external
             AND {owned}
           ORDER BY i.updated_at DESC, i.id"#,
        owned = owners::owned_by_sql(),
    ))
    .bind(actor.id)
    .bind(&groups)
    .fetch_all(&mut *conn)
    .await?;

    // Rule problems, for the tables the person owns records in
    let owned_ids: HashSet<Uuid> = rows.iter().map(|r| r.item.id).collect();
    let mut type_ids: Vec<Uuid> = rows.iter().map(|r| r.item.item_type_id).collect();
    type_ids.sort();
    type_ids.dedup();
    let mut tables = TableCache::default();
    let mut problems: HashMap<Uuid, Vec<WorkProblem>> = HashMap::new();
    for type_id in &type_ids {
        let field_names: HashMap<String, String> = tables
            .get(&pool, *type_id)
            .await?
            .1
            .iter()
            .map(|f| (f.key.clone(), f.name.clone()))
            .collect();
        for v in data_quality::find_violations(&pool, *type_id).await? {
            if !owned_ids.contains(&v.item_id) {
                continue;
            }
            let entry = problems.entry(v.item_id).or_default();
            if entry
                .iter()
                .any(|p| p.field_key == v.field_key && p.kind == kind_key(v.kind))
            {
                continue;
            }
            entry.push(WorkProblem {
                field_name: field_names
                    .get(&v.field_key)
                    .cloned()
                    .unwrap_or_else(|| v.field_key.clone()),
                field_key: v.field_key,
                kind: kind_key(v.kind),
            });
        }
    }

    let mut suspect = Vec::new();
    let mut with_problems = Vec::new();
    let mut in_progress = Vec::new();
    let mut counts = Counts {
        waiting: 0,
        design_waiting: 0,
        suspect: 0,
        problems: 0,
        in_progress: 0,
        owned: rows.len(),
    };
    for row in rows {
        let item = row.item;
        let is_suspect = row.suspect_links > 0;
        let item_problems = problems.remove(&item.id).unwrap_or_default();
        let active =
            item.lifecycle_state == LIFECYCLE_DRAFT || item.lifecycle_state == LIFECYCLE_IN_REVIEW;
        counts.suspect += is_suspect as usize;
        counts.problems += !item_problems.is_empty() as usize;
        counts.in_progress += active as usize;
        let wanted = (is_suspect && suspect.len() < SECTION_LIMIT)
            || (!item_problems.is_empty() && with_problems.len() < SECTION_LIMIT)
            || (active && in_progress.len() < SECTION_LIMIT);
        if !wanted {
            continue;
        }
        let (item_type, fields) = tables.get(&pool, item.item_type_id).await?;
        let item_type = item_type.clone();
        let label = get_item_label(&item, fields, &item_type);
        let owner = owners::effective_owner(&mut conn, &item, &item_type).await?;
        let work = WorkItem {
            id: item.id,
            item_code: item.item_code.clone(),
            revision: item.revision.clone(),
            label,
            lifecycle_state: item.lifecycle_state.clone(),
            type_slug: item_type.slug.clone(),
            type_name: item_type.name.clone(),
            type_icon: item_type.icon.clone(),
            owner,
            updated_at: item.updated_at,
            suspect_links: row.suspect_links,
            problems: item_problems,
        };
        if is_suspect && suspect.len() < SECTION_LIMIT {
            suspect.push(work.clone());
        }
        if !work.problems.is_empty() && with_problems.len() < SECTION_LIMIT {
            with_problems.push(work.clone());
        }
        if active && in_progress.len() < SECTION_LIMIT {
            in_progress.push(work);
        }
    }
    let design_waiting = super::design::waiting_for(&mut conn, &actor).await?;
    counts.design_waiting = design_waiting.len();
    drop(conn);

    let Json(pending) = super::items::list_approvals(State(pool.clone()), actor.clone()).await?;
    let waiting: Vec<PendingApproval> = pending.into_iter().filter(|p| p.can_decide).collect();
    counts.waiting = waiting.len();

    Ok(Json(MyWork {
        counts,
        waiting,
        design_waiting,
        suspect,
        problems: with_problems,
        in_progress,
    }))
}
