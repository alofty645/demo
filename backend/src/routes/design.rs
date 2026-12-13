//! Design drafts: review screen, lists, submit / approve / reject / discard,
//! and a shared dashboard's owner and approval flow.

use axum::{
    extract::{Path, Query, State},
    Extension, Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::actor::Actor;
use crate::approvals::FlowStep;
use crate::design::review::{self, Change, TargetInfo};
use crate::design::{
    self, ChartScope, DesignPolicy, Draft, DraftParam, Target, DRAFT_COLUMNS, STATE_IN_REVIEW,
};
use crate::error::{AppError, AppResult};
use crate::owners::{self, OwnerRef};
use crate::routes::approval_flows::{self, FlowInput, FlowStepView};

#[derive(Debug, Serialize)]
pub struct DecisionView {
    pub step: i32,
    pub user_id: Uuid,
    pub user_name: String,
    pub decision: String,
    pub comment: Option<String>,
    pub decided_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct DraftDetail {
    pub draft: Draft,
    pub target: TargetInfo,
    pub steps: Vec<FlowStepView>,
    pub decisions: Vec<DecisionView>,
    pub can_decide: bool,
    pub decide_blocker: Option<String>,
    pub waiting_on: Vec<String>,
    pub changes: Vec<Change>,
}

#[derive(Debug, Serialize)]
pub struct DraftSummary {
    pub id: Uuid,
    pub state: String,
    pub target: TargetInfo,
    pub author: String,
    pub author_id: Option<Uuid>,
    pub note: Option<String>,
    pub reject_comment: Option<String>,
    pub rejected_by: Option<String>,
    pub step_name: Option<String>,
    pub step_number: i32,
    pub step_count: usize,
    pub changes: usize,
    pub can_decide: bool,
    pub submitted_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

async fn detail(conn: &mut PgConnection, draft: Draft, actor: &Actor) -> AppResult<DraftDetail> {
    let target = review::target_info(conn, draft.target()).await?;
    let steps = if draft.state == STATE_IN_REVIEW {
        draft.steps().to_vec()
    } else {
        review::flow_for(conn, draft.target()).await?
    };
    let steps = approval_flows::step_views(conn, steps).await?;
    let decisions =
        sqlx::query_as::<_, (i32, Uuid, String, String, Option<String>, DateTime<Utc>)>(
            r#"SELECT d.step, d.user_id, u.name, d.decision, d.comment, d.decided_at
           FROM design_decisions d JOIN users u ON u.id = d.user_id
           WHERE d.draft_id = $1 ORDER BY d.decided_at, d.id"#,
        )
        .bind(draft.id)
        .fetch_all(&mut *conn)
        .await?
        .into_iter()
        .map(
            |(step, user_id, user_name, decision, comment, decided_at)| DecisionView {
                step,
                user_id,
                user_name,
                decision,
                comment,
                decided_at,
            },
        )
        .collect();
    let (deciders, approved, blocker) = review::decide_state(conn, &draft, actor).await?;
    let waiting_on = match draft.step() {
        Some(step) if draft.state == STATE_IN_REVIEW => {
            crate::approvals::still_waiting_on(step, &deciders, &approved)
                .into_iter()
                .map(|p| p.name)
                .collect()
        }
        _ => Vec::new(),
    };
    let changes = review::changes(conn, &draft).await?;
    Ok(DraftDetail {
        draft,
        target,
        steps,
        decisions,
        can_decide: blocker.is_none(),
        decide_blocker: blocker,
        waiting_on,
        changes,
    })
}

async fn summary(conn: &mut PgConnection, draft: Draft, actor: &Actor) -> AppResult<DraftSummary> {
    let target = review::target_info(conn, draft.target()).await?;
    let changes = review::changes(conn, &draft).await?.len();
    let (_, _, blocker) = review::decide_state(conn, &draft, actor).await?;
    Ok(DraftSummary {
        id: draft.id,
        target,
        author: draft.created_by.clone(),
        author_id: draft.created_by_id,
        note: draft.note.clone(),
        reject_comment: draft.reject_comment.clone(),
        rejected_by: draft.rejected_by.clone(),
        step_name: draft
            .step()
            .filter(|_| draft.state == STATE_IN_REVIEW)
            .map(|s| s.name.clone()),
        step_number: draft.current_step + 1,
        step_count: draft.steps().len(),
        changes,
        can_decide: blocker.is_none(),
        submitted_at: draft.submitted_at,
        updated_at: draft.updated_at,
        state: draft.state,
    })
}

/// Open drafts the acting person can decide now (for My work).
pub async fn waiting_for(conn: &mut PgConnection, actor: &Actor) -> AppResult<Vec<DraftSummary>> {
    let drafts = sqlx::query_as::<_, Draft>(&format!(
        "SELECT {} FROM design_drafts WHERE state = 'in_review' ORDER BY submitted_at, id",
        DRAFT_COLUMNS
    ))
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::new();
    for draft in drafts {
        let s = summary(conn, draft, actor).await?;
        if s.can_decide {
            out.push(s);
        }
    }
    Ok(out)
}

/// `GET /api/design-drafts/{id}`
pub async fn get_draft(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> AppResult<Json<DraftDetail>> {
    let mut conn = pool.acquire().await?;
    let draft = design::draft_for_read(&mut conn, id).await?;
    Ok(Json(detail(&mut conn, draft, &actor).await?))
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    /// The acting person's own open drafts
    pub mine: Option<String>,
    /// Drafts in review the acting person can decide
    pub waiting: Option<String>,
}

fn flag(v: &Option<String>) -> bool {
    matches!(v.as_deref(), Some("1" | "true" | "yes"))
}

/// `GET /api/design-drafts?mine=1|waiting=1` → open drafts (all, mine, or
/// waiting on me), oldest first.
pub async fn list_drafts(
    State(pool): State<PgPool>,
    actor: Actor,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<Vec<DraftSummary>>> {
    let mut conn = pool.acquire().await?;
    if flag(&query.waiting) {
        return Ok(Json(waiting_for(&mut conn, &actor).await?));
    }
    let drafts = sqlx::query_as::<_, Draft>(&format!(
        "SELECT {} FROM design_drafts WHERE state IN ('draft', 'in_review') \
         AND ($1::uuid IS NULL OR created_by_id = $1) ORDER BY created_at, id",
        DRAFT_COLUMNS
    ))
    .bind(flag(&query.mine).then_some(actor.id))
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(drafts.len());
    for draft in drafts {
        out.push(summary(&mut conn, draft, &actor).await?);
    }
    Ok(Json(out))
}

#[derive(Debug, Deserialize)]
pub struct SubmitInput {
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DecideInput {
    pub comment: Option<String>,
}

/// `POST /api/design-drafts/{id}/submit` `{ note? }`
pub async fn submit_draft(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(id): Path<Uuid>,
    body: Option<Json<SubmitInput>>,
) -> AppResult<Json<DraftDetail>> {
    let mut tx = pool.begin().await?;
    let draft = review::submit(&mut tx, id, &actor, body.and_then(|b| b.0.note)).await?;
    let out = detail(&mut tx, draft, &actor).await?;
    tx.commit().await?;
    Ok(Json(out))
}

/// `POST /api/design-drafts/{id}/approve` `{ comment? }`: the last step publishes.
pub async fn approve_draft(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(id): Path<Uuid>,
    body: Option<Json<DecideInput>>,
) -> AppResult<Json<DraftDetail>> {
    let mut tx = pool.begin().await?;
    let draft = review::approve(&mut tx, id, &actor, body.and_then(|b| b.0.comment)).await?;
    let out = detail(&mut tx, draft, &actor).await?;
    tx.commit().await?;
    Ok(Json(out))
}

/// `POST /api/design-drafts/{id}/reject` `{ comment }`: back to the author.
pub async fn reject_draft(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Json(input): Json<DecideInput>,
) -> AppResult<Json<DraftDetail>> {
    let mut tx = pool.begin().await?;
    let draft = review::reject(&mut tx, id, &actor, input.comment.unwrap_or_default()).await?;
    let out = detail(&mut tx, draft, &actor).await?;
    tx.commit().await?;
    Ok(Json(out))
}

/// `POST /api/design-drafts/{id}/discard`
pub async fn discard_draft(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let mut tx = pool.begin().await?;
    review::discard(&mut tx, id, &actor).await?;
    tx.commit().await?;
    Ok(Json(json!({ "discarded": id })))
}

// ------------------------------------------------ Shared dashboard owner and flow

async fn dashboard_exists(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    let found: Option<Uuid> = sqlx::query_scalar("SELECT id FROM dashboards WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    found
        .map(|_| ())
        .ok_or_else(|| AppError::NotFound("Dashboard not found".into()))
}

/// The settings to show: the draft's (with `?draft=`) or live.
async fn settings_for(
    conn: &mut PgConnection,
    id: Uuid,
    query: &design::DraftQuery,
) -> AppResult<Value> {
    dashboard_exists(conn, id).await?;
    let live = review::dashboard_settings(conn, id).await?;
    let (_, draft) = design::read_scope(conn, query, Target::Dashboard(id)).await?;
    Ok(match draft {
        Some(d) => {
            let mut merged = live;
            if let (Some(m), Some(c)) = (merged.as_object_mut(), d.content.as_object()) {
                for (k, v) in c {
                    m.insert(k.clone(), v.clone());
                }
            }
            merged
        }
        None => live,
    })
}

async fn owner_view(conn: &mut PgConnection, owner: &Value) -> AppResult<Value> {
    match serde_json::from_value::<Option<OwnerRef>>(owner.clone()).unwrap_or(None) {
        Some(o) => {
            let name = owners::owner_name(conn, o).await?;
            Ok(json!({ "kind": o.kind, "id": o.id, "name": name }))
        }
        None => Ok(Value::Null),
    }
}

/// `GET /api/dashboards/{id}/owner?draft=` → `{ dashboard_id, owner }`
pub async fn get_dashboard_owner(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Query(query): DraftParam,
) -> AppResult<Json<Value>> {
    let mut conn = pool.acquire().await?;
    let settings = settings_for(&mut conn, id, &query).await?;
    let owner = owner_view(&mut conn, &settings["owner"]).await?;
    Ok(Json(json!({ "dashboard_id": id, "owner": owner })))
}

#[derive(Debug, Deserialize)]
pub struct OwnerInput {
    pub owner: Option<OwnerRef>,
}

/// `PUT /api/dashboards/{id}/owner?draft=` `{ owner | null }`: into the draft
/// (or live while design approvals are off).
pub async fn put_dashboard_owner(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Query(query): DraftParam,
    Json(input): Json<OwnerInput>,
) -> AppResult<Json<Value>> {
    let mut tx = pool.begin().await?;
    dashboard_exists(&mut tx, id).await?;
    let (scope, _) =
        design::write_scope(&mut tx, policy, &query, Target::Dashboard(id), &actor).await?;
    if let Some(owner) = input.owner {
        owners::check_exists(&mut tx, owner, "owner").await?;
    }
    match scope {
        ChartScope::Draft(draft_id) => {
            design::merge_content(&mut tx, draft_id, json!({ "owner": input.owner })).await?;
        }
        ChartScope::Live => {
            let (user, group) = OwnerRef::columns(input.owner);
            sqlx::query(
                "UPDATE dashboards SET owner_user_id = $2, owner_group_id = $3, updated_at = now() WHERE id = $1",
            )
            .bind(id)
            .bind(user)
            .bind(group)
            .execute(&mut *tx)
            .await?;
        }
    }
    let owner = owner_view(&mut tx, &json!(input.owner)).await?;
    tx.commit().await?;
    Ok(Json(json!({ "dashboard_id": id, "owner": owner })))
}

#[derive(Debug, Serialize)]
pub struct DashboardFlow {
    pub dashboard_id: Uuid,
    pub is_default: bool,
    pub steps: Vec<FlowStepView>,
}

async fn flow_view(conn: &mut PgConnection, id: Uuid, flow: &Value) -> AppResult<DashboardFlow> {
    let steps: Vec<FlowStep> = serde_json::from_value(flow.clone()).unwrap_or_default();
    let is_default = steps.is_empty();
    let steps = if is_default {
        crate::approvals::default_flow()
    } else {
        steps
    };
    Ok(DashboardFlow {
        dashboard_id: id,
        is_default,
        steps: approval_flows::step_views(conn, steps).await?,
    })
}

/// `GET /api/dashboards/{id}/approval-flow?draft=`: who approves changes to it.
pub async fn get_dashboard_flow(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Query(query): DraftParam,
) -> AppResult<Json<DashboardFlow>> {
    let mut conn = pool.acquire().await?;
    let settings = settings_for(&mut conn, id, &query).await?;
    Ok(Json(flow_view(&mut conn, id, &settings["flow"]).await?))
}

/// `PUT /api/dashboards/{id}/approval-flow?draft=` `{ steps }` (same body as
/// a table's flow; `[]` = default, any approver). The change is decided by the
/// flow in force now.
pub async fn put_dashboard_flow(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Query(query): DraftParam,
    Json(input): Json<FlowInput>,
) -> AppResult<Json<DashboardFlow>> {
    let mut tx = pool.begin().await?;
    dashboard_exists(&mut tx, id).await?;
    let (scope, _) =
        design::write_scope(&mut tx, policy, &query, Target::Dashboard(id), &actor).await?;
    let steps = approval_flows::validate_steps(&mut tx, &input).await?;
    let stored: Value = if steps.is_empty() {
        Value::Null
    } else {
        json!(steps)
    };
    match scope {
        ChartScope::Draft(draft_id) => {
            design::merge_content(&mut tx, draft_id, json!({ "flow": stored })).await?;
        }
        ChartScope::Live => review::write_dashboard_flow(&mut tx, id, &steps).await?,
    }
    let out = flow_view(&mut tx, id, &stored).await?;
    tx.commit().await?;
    Ok(Json(out))
}

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    /// A table's slug: its design changes and its Dashboard tab's
    pub item_type: Option<String>,
    pub dashboard: Option<Uuid>,
    pub limit: Option<i64>,
}

/// One published design change: who proposed it and who approved it.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct DesignAuditRow {
    pub id: Uuid,
    pub draft_id: Option<Uuid>,
    pub target_kind: String,
    pub target_name: String,
    pub type_slug: Option<String>,
    pub dashboard_id: Option<Uuid>,
    pub element: String,
    pub element_key: Option<String>,
    pub element_name: String,
    pub action: String,
    pub before: Option<Value>,
    pub after: Option<Value>,
    pub proposed_by: String,
    pub approved_by: String,
    pub published_at: DateTime<Utc>,
}

/// `GET /api/design-audit?item_type=<slug>&dashboard=<id>&limit=` → published
/// design changes, newest first (max 500, default 200).
pub async fn list_design_audit(
    State(pool): State<PgPool>,
    Query(q): Query<AuditQuery>,
) -> AppResult<Json<Vec<DesignAuditRow>>> {
    let limit = q.limit.unwrap_or(200).clamp(1, 500);
    let rows = sqlx::query_as::<_, DesignAuditRow>(
        r#"SELECT a.id, a.draft_id, a.target_kind, a.target_name, t.slug AS type_slug,
                  a.dashboard_id, a.element, a.element_key, a.element_name, a.action, a.before,
                  a.after, a.proposed_by, a.approved_by, a.published_at
           FROM design_audit a LEFT JOIN item_types t ON t.id = a.item_type_id
           WHERE ($1::text IS NULL OR t.slug = $1)
             AND ($2::uuid IS NULL OR a.dashboard_id = $2)
           ORDER BY a.published_at DESC, a.id DESC
           LIMIT $3"#,
    )
    .bind(&q.item_type)
    .bind(q.dashboard)
    .bind(limit)
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}
