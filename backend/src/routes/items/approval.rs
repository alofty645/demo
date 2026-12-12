//! `GET /api/items/{id}/approval`: everything the review screen needs for one
//! revision: its approval requests step by step, whether the acting user can
//! decide, and what changed since the previous revision.

use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::Actor;
use crate::approvals::{self, ApprovalRequest, Decision, Person, REQUEST_COLUMNS};
use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::snapshot::{self, FieldChange, Snapshot};

use super::hydrate::{get_fields_for_type, load_item_type};
use super::revisions::RevisionRef;

#[derive(Debug, Serialize)]
pub struct StepView {
    pub name: String,
    pub rule: String,
    /// No named approvers: anyone with the Approver role
    pub anyone_with_role: bool,
    /// Who can decide it (the submitter left out)
    pub approvers: Vec<Person>,
    /// `approved`, `current`, `rejected`, `waiting` (not reached yet) or
    /// `not_reached` (the request ended before it)
    pub status: String,
    pub decisions: Vec<Decision>,
}

#[derive(Debug, Serialize)]
pub struct RequestView {
    pub id: Uuid,
    pub status: String,
    pub submitted_by: String,
    pub submitted_by_id: Option<Uuid>,
    pub submitted_at: DateTime<Utc>,
    pub note: Option<String>,
    pub closed_at: Option<DateTime<Utc>>,
    pub current_step: i32,
    pub steps: Vec<StepView>,
}

#[derive(Debug, Serialize)]
pub struct ApprovalDiff {
    /// The revision this one is compared with; `None` for a first revision,
    /// where every filled column shows as added
    pub against: Option<RevisionRef>,
    pub changes: Vec<FieldChange>,
    /// Columns compared (lookups excluded), to say how many did not change
    pub column_count: usize,
}

#[derive(Debug, Serialize)]
pub struct ItemApproval {
    pub item: RevisionRef,
    pub type_slug: String,
    pub type_name: String,
    /// Newest first; the first is the open one while the record is In Review
    pub requests: Vec<RequestView>,
    pub can_decide: bool,
    /// Why the acting user can't decide, while a request is open
    pub decide_blocker: Option<String>,
    pub diff: ApprovalDiff,
}

pub async fn get_item_approval(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
) -> AppResult<Json<ItemApproval>> {
    let item =
        sqlx::query_as::<_, Item>(&format!("SELECT {} FROM items WHERE id = $1", ITEM_COLUMNS))
            .bind(id)
            .fetch_optional(&pool)
            .await?
            .ok_or_else(|| AppError::NotFound("Record not found".to_string()))?;
    let item_type = load_item_type(&pool, item.item_type_id).await?;
    let fields = get_fields_for_type(&pool, item.item_type_id).await?;
    let label_key = item_type.label_field_key.as_deref();
    let as_ref = |i: &Item| RevisionRef {
        id: i.id,
        item_code: i.item_code.clone(),
        revision: i.revision.clone(),
        lifecycle_state: i.lifecycle_state.clone(),
        label: snapshot::label_for(i, &fields, label_key),
    };

    let mut conn = pool.acquire().await?;
    let requests = sqlx::query_as::<_, ApprovalRequest>(&format!(
        "SELECT {} FROM approval_requests WHERE item_id = $1 ORDER BY submitted_at DESC, id DESC",
        REQUEST_COLUMNS
    ))
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let ids: Vec<Uuid> = requests.iter().map(|r| r.id).collect();
    let mut decisions = approvals::decisions_for(&mut conn, &ids).await?;

    let mut can_decide = false;
    let mut decide_blocker = None;
    let mut views = Vec::with_capacity(requests.len());
    for request in &requests {
        let request_decisions = decisions.remove(&request.id).unwrap_or_default();
        let mut steps = Vec::with_capacity(request.steps.len());
        for (i, step) in request.steps.iter().enumerate() {
            let i = i as i32;
            let approvers =
                approvals::step_deciders(&mut conn, step, request.submitted_by_id).await?;
            let status = match request.status.as_str() {
                "approved" => "approved",
                "rejected" if i < request.current_step => "approved",
                "rejected" if i == request.current_step => "rejected",
                "rejected" => "not_reached",
                _ if i < request.current_step => "approved",
                _ if i == request.current_step => "current",
                _ => "waiting",
            };
            if status == "current" && item.lifecycle_state == LIFECYCLE_IN_REVIEW {
                let approved: Vec<Uuid> = request_decisions
                    .iter()
                    .filter(|d| d.step == i && d.decision == "approve")
                    .map(|d| d.user_id)
                    .collect();
                decide_blocker = approvals::decide_blocker(&actor, request, &approvers, &approved);
                can_decide = decide_blocker.is_none();
            }
            steps.push(StepView {
                name: step.name.clone(),
                rule: step.rule.clone(),
                anyone_with_role: step.approver_ids.is_empty(),
                approvers,
                status: status.to_string(),
                decisions: request_decisions
                    .iter()
                    .filter(|d| d.step == i)
                    .cloned()
                    .collect(),
            });
        }
        views.push(RequestView {
            id: request.id,
            status: request.status.clone(),
            submitted_by: request.submitted_by.clone(),
            submitted_by_id: request.submitted_by_id,
            submitted_at: request.submitted_at,
            note: request.note.clone(),
            closed_at: request.closed_at,
            current_step: request.current_step,
            steps,
        });
    }

    // What changed: against the revision before this one
    let previous = sqlx::query_as::<_, Item>(&format!(
        r#"SELECT {} FROM items
           WHERE item_type_id = $1 AND item_code = $2 AND id <> $3
             AND (created_at, id) < ($4, $3)
           ORDER BY created_at DESC, id DESC LIMIT 1"#,
        ITEM_COLUMNS
    ))
    .bind(item.item_type_id)
    .bind(&item.item_code)
    .bind(item.id)
    .bind(item.created_at)
    .fetch_optional(&mut *conn)
    .await?;
    let mut loaded = vec![item.clone()];
    loaded.extend(previous.iter().cloned());
    let snapshots = snapshot::load_snapshots(&mut conn, &loaded).await?;
    let empty = Snapshot {
        properties: serde_json::json!({}),
        links: Default::default(),
    };
    let before = previous
        .as_ref()
        .map(|p| &snapshots[&p.id])
        .unwrap_or(&empty);
    let changes = snapshot::diff(&fields, before, &snapshots[&item.id]);
    let column_count = fields.iter().filter(|f| f.data_type != "lookup").count();

    Ok(Json(ItemApproval {
        item: as_ref(&item),
        type_slug: item_type.slug.clone(),
        type_name: item_type.name.clone(),
        requests: views,
        can_decide,
        decide_blocker,
        diff: ApprovalDiff {
            against: previous.as_ref().map(as_ref),
            changes,
            column_count,
        },
    }))
}
