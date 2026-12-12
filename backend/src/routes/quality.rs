//! Data quality dashboard: per table, how many records break a rule of each
//! kind, and the share of records that break none. Computed on request over
//! latest, non-Obsolete revisions.

use std::collections::{BTreeMap, HashSet};

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::data_quality::{find_violations, ViolationKind};
use crate::error::{AppError, AppResult};
use crate::routes::items::hydrate::get_item_type_by_slug;

const KINDS: [(ViolationKind, &str); 5] = [
    (ViolationKind::MissingRequired, "missing_required"),
    (ViolationKind::Duplicate, "duplicate"),
    (ViolationKind::OutOfRange, "out_of_range"),
    (ViolationKind::PatternMismatch, "pattern_mismatch"),
    (ViolationKind::ObsoleteLink, "obsolete_link"),
];

#[derive(Serialize)]
pub struct TableQuality {
    pub slug: String,
    pub name: String,
    pub icon: String,
    pub record_count: i64,
    pub clean_pct: f64,
    /// Records with at least one violation of each kind
    pub counts: BTreeMap<&'static str, usize>,
}

#[derive(Serialize)]
pub struct QualityReport {
    pub overall_clean_pct: f64,
    pub tables: Vec<TableQuality>,
}

fn pct(clean: i64, total: i64) -> f64 {
    if total == 0 {
        100.0
    } else {
        (clean as f64 * 1000.0 / total as f64).round() / 10.0
    }
}

/// `GET /api/quality`
pub async fn get_quality(State(pool): State<PgPool>) -> AppResult<Json<QualityReport>> {
    let types: Vec<(Uuid, String, String, String, i64)> = sqlx::query_as(
        r#"SELECT t.id, t.slug, t.name, t.icon,
                  (SELECT count(*) FROM items i
                   WHERE i.item_type_id = t.id AND i.is_latest AND i.lifecycle_state <> 'Obsolete')
           FROM item_types t ORDER BY t.name"#,
    )
    .fetch_all(&pool)
    .await?;

    let mut tables = Vec::new();
    let (mut all_clean, mut all_records) = (0i64, 0i64);
    for (id, slug, name, icon, record_count) in types {
        let violations = find_violations(&pool, id).await?;
        let mut counts = BTreeMap::new();
        for (kind, label) in KINDS {
            let records: HashSet<Uuid> = violations
                .iter()
                .filter(|v| v.kind == kind)
                .map(|v| v.item_id)
                .collect();
            counts.insert(label, records.len());
        }
        let dirty: HashSet<Uuid> = violations.iter().map(|v| v.item_id).collect();
        let clean = record_count - dirty.len() as i64;
        all_clean += clean;
        all_records += record_count;
        tables.push(TableQuality {
            slug,
            name,
            icon,
            record_count,
            clean_pct: pct(clean, record_count),
            counts,
        });
    }

    Ok(Json(QualityReport {
        overall_clean_pct: pct(all_clean, all_records),
        tables,
    }))
}

#[derive(Deserialize)]
pub struct IssueQuery {
    pub kind: Option<String>,
    pub field: Option<String>,
}

/// `GET /api/quality/{slug}/items?kind=&field=`: the ids of the records
/// behind a count, for the table's issue filter. No kind = any issue.
pub async fn get_issue_items(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(query): Query<IssueQuery>,
) -> AppResult<Json<Vec<Uuid>>> {
    let kind = match query.kind.as_deref().filter(|k| !k.is_empty()) {
        None => None,
        Some(k) => Some(
            KINDS
                .iter()
                .find(|(_, name)| *name == k)
                .map(|(kind, _)| *kind)
                .ok_or_else(|| {
                    AppError::BadRequest(format!(
                        "Unknown issue kind '{}'; use one of: {}",
                        k,
                        KINDS.map(|(_, n)| n).join(", ")
                    ))
                })?,
        ),
    };
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut seen = HashSet::new();
    let ids = find_violations(&pool, item_type.id)
        .await?
        .into_iter()
        .filter(|v| kind.is_none_or(|k| v.kind == k))
        .filter(|v| query.field.as_deref().is_none_or(|f| v.field_key == f))
        .filter(|v| seen.insert(v.item_id))
        .map(|v| v.item_id)
        .collect();
    Ok(Json(ids))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_round_to_one_decimal() {
        assert_eq!(pct(2, 3), 66.7);
        assert_eq!(pct(0, 0), 100.0);
    }
}
