//! Design drafts: changes to a table's design or a dashboard are made in a
//! draft, reviewed through an approval flow and published as one batch.
//!
//! - A dashboard draft (a table's own Dashboard tab, or a shared dashboard)
//!   holds copies of the live charts as ordinary `dashboard_charts` rows with
//!   `draft_id` set and `source_chart_id` naming the live chart each copies.
//!   Every chart endpoint works on those rows when given `?draft=`.
//! - Settings that are not chart rows (a shared dashboard's name, owner and
//!   flow) live in the draft's `content`.
//! - Only the author edits a draft, and only while it is a `draft`; there is
//!   at most one open draft per target.
//!
//! Live design writes without a draft are refused with 409 `DRAFT_REQUIRED`
//! when [`DesignPolicy::approvals`] is on (the default in `main`).

pub mod review;

use axum::extract::Query;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::actor::Actor;
use crate::approvals::FlowStep;
use crate::error::{AppError, AppResult};

/// Whether design changes must go through a draft. On in `main` (set by
/// `DESIGN_APPROVALS`, default on); off in [`crate::build_router`] so tests of
/// other features and the demo seeder can set things up directly.
#[derive(Debug, Clone, Copy)]
pub struct DesignPolicy {
    pub approvals: bool,
}

impl DesignPolicy {
    /// `DESIGN_APPROVALS`: on unless set to off/false/0.
    pub fn from_env() -> Self {
        let v = std::env::var("DESIGN_APPROVALS").unwrap_or_default();
        DesignPolicy {
            approvals: !matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "off" | "false" | "0"
            ),
        }
    }
}

pub const KIND_TABLE: &str = "table";
pub const KIND_TABLE_DASHBOARD: &str = "table_dashboard";
pub const KIND_DASHBOARD: &str = "dashboard";

pub const STATE_DRAFT: &str = "draft";
pub const STATE_IN_REVIEW: &str = "in_review";
pub const STATE_PUBLISHED: &str = "published";
pub const STATE_DISCARDED: &str = "discarded";

/// What a draft changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A table's columns, rules, owner and approval flow
    Table(Uuid),
    /// A table's own Dashboard tab
    TableDashboard(Uuid),
    /// A shared dashboard
    Dashboard(Uuid),
}

impl Target {
    pub fn kind(&self) -> &'static str {
        match self {
            Target::Table(_) => KIND_TABLE,
            Target::TableDashboard(_) => KIND_TABLE_DASHBOARD,
            Target::Dashboard(_) => KIND_DASHBOARD,
        }
    }

    pub fn id(&self) -> Uuid {
        match self {
            Target::Table(id) | Target::TableDashboard(id) | Target::Dashboard(id) => *id,
        }
    }

    fn item_type_id(&self) -> Option<Uuid> {
        match self {
            Target::Table(id) | Target::TableDashboard(id) => Some(*id),
            Target::Dashboard(_) => None,
        }
    }

    fn dashboard_id(&self) -> Option<Uuid> {
        match self {
            Target::Dashboard(id) => Some(*id),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Draft {
    pub id: Uuid,
    pub target_kind: String,
    pub item_type_id: Option<Uuid>,
    pub dashboard_id: Option<Uuid>,
    pub base_version: i32,
    pub content: Value,
    pub state: String,
    pub steps: Option<sqlx::types::Json<Vec<FlowStep>>>,
    pub current_step: i32,
    pub note: Option<String>,
    pub reject_comment: Option<String>,
    pub rejected_by: Option<String>,
    pub created_by: String,
    pub created_by_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub submitted_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
}

pub const DRAFT_COLUMNS: &str = "id, target_kind, item_type_id, dashboard_id, base_version, \
     content, state, steps, current_step, note, reject_comment, rejected_by, created_by, \
     created_by_id, created_at, updated_at, submitted_at, closed_at";

impl Draft {
    pub fn target(&self) -> Target {
        match self.target_kind.as_str() {
            KIND_TABLE => Target::Table(self.item_type_id.unwrap_or_default()),
            KIND_TABLE_DASHBOARD => Target::TableDashboard(self.item_type_id.unwrap_or_default()),
            _ => Target::Dashboard(self.dashboard_id.unwrap_or_default()),
        }
    }

    pub fn is_open(&self) -> bool {
        self.state == STATE_DRAFT || self.state == STATE_IN_REVIEW
    }

    pub fn steps(&self) -> &[FlowStep] {
        self.steps.as_ref().map(|s| s.0.as_slice()).unwrap_or(&[])
    }

    pub fn step(&self) -> Option<&FlowStep> {
        let steps = self.steps();
        steps.get((self.current_step.max(0) as usize).min(steps.len().saturating_sub(1)))
    }
}

/// `?draft=<id>` on design endpoints.
#[derive(Debug, Default, Deserialize)]
pub struct DraftQuery {
    pub draft: Option<Uuid>,
}

pub type DraftParam = Query<DraftQuery>;

/// Which chart rows a dashboard endpoint reads or writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartScope {
    Live,
    Draft(Uuid),
}

impl ChartScope {
    pub fn draft_id(&self) -> Option<Uuid> {
        match self {
            ChartScope::Live => None,
            ChartScope::Draft(id) => Some(*id),
        }
    }
}

pub(crate) fn conflict(
    code: &'static str,
    message: impl Into<String>,
    details: Option<Value>,
) -> AppError {
    AppError::CodedConflict {
        code,
        message: message.into(),
        details,
    }
}

/// The target's version (bumped on every publish).
pub async fn current_version(conn: &mut PgConnection, target: Target) -> AppResult<i32> {
    let sql = match target {
        Target::Table(_) => "SELECT design_version FROM item_types WHERE id = $1",
        Target::TableDashboard(_) => "SELECT dashboard_version FROM item_types WHERE id = $1",
        Target::Dashboard(_) => "SELECT design_version FROM dashboards WHERE id = $1",
    };
    sqlx::query_scalar(sql)
        .bind(target.id())
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| AppError::NotFound("Not found".into()))
}

/// Lock the target's row so two people can't open drafts or publish at once.
pub(crate) async fn lock_target(conn: &mut PgConnection, target: Target) -> AppResult<()> {
    let sql = match target {
        Target::Dashboard(_) => "SELECT id FROM dashboards WHERE id = $1 FOR UPDATE",
        _ => "SELECT id FROM item_types WHERE id = $1 FOR UPDATE",
    };
    sqlx::query(sql)
        .bind(target.id())
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| AppError::NotFound("Not found".into()))?;
    Ok(())
}

/// The target's open draft (`draft` or `in_review`), if any.
pub async fn open_for_target(conn: &mut PgConnection, target: Target) -> AppResult<Option<Draft>> {
    Ok(sqlx::query_as::<_, Draft>(&format!(
        "SELECT {} FROM design_drafts WHERE target_kind = $1 AND COALESCE(item_type_id, dashboard_id) = $2 \
         AND state IN ('draft', 'in_review')",
        DRAFT_COLUMNS
    ))
    .bind(target.kind())
    .bind(target.id())
    .fetch_optional(&mut *conn)
    .await?)
}

/// One draft by id, locked.
pub async fn draft_for_update(conn: &mut PgConnection, id: Uuid) -> AppResult<Draft> {
    sqlx::query_as::<_, Draft>(&format!(
        "SELECT {} FROM design_drafts WHERE id = $1 FOR UPDATE",
        DRAFT_COLUMNS
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| AppError::NotFound("Draft not found".into()))
}

/// The settings a dashboard draft keeps outside chart rows, copied from live.
async fn initial_content(conn: &mut PgConnection, target: Target) -> AppResult<Value> {
    match target {
        Target::Dashboard(id) => review::dashboard_settings(conn, id).await,
        Target::TableDashboard(_) => Ok(json!({})),
        Target::Table(_) => Ok(json!({})),
    }
}

/// The actor's open draft of `target`, opening one (with copies of the live
/// charts) when there is none. 409 `DRAFT_OPEN` when someone else holds the
/// target's draft, `DRAFT_IN_REVIEW` when the actor's own is waiting on review.
pub async fn open_draft(
    conn: &mut PgConnection,
    target: Target,
    actor: &Actor,
) -> AppResult<Draft> {
    lock_target(conn, target).await?;
    if let Some(draft) = open_for_target(conn, target).await? {
        if draft.created_by_id != Some(actor.id) {
            return Err(conflict(
                "DRAFT_OPEN",
                format!("{} is already editing a draft of this", draft.created_by),
                Some(json!({ "author": draft.created_by, "draft_id": draft.id })),
            ));
        }
        if draft.state == STATE_IN_REVIEW {
            return Err(conflict(
                "DRAFT_IN_REVIEW",
                "Your draft is waiting on review; it can't change until it is approved or rejected",
                Some(json!({ "draft_id": draft.id })),
            ));
        }
        return Ok(draft);
    }
    if let Target::Table(id) | Target::TableDashboard(id) = target {
        let external: bool = sqlx::query_scalar("SELECT is_external FROM item_types WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
        if external && matches!(target, Target::Table(_)) {
            return Err(AppError::Locked(
                "Windchill tables follow Windchill; their columns can't be changed here".into(),
            ));
        }
    }
    let base_version = current_version(conn, target).await?;
    let content = initial_content(conn, target).await?;
    let draft = sqlx::query_as::<_, Draft>(&format!(
        r#"INSERT INTO design_drafts (id, target_kind, item_type_id, dashboard_id, base_version,
               content, state, created_by, created_by_id)
           VALUES ($1, $2, $3, $4, $5, $6, 'draft', $7, $8) RETURNING {}"#,
        DRAFT_COLUMNS
    ))
    .bind(Uuid::now_v7())
    .bind(target.kind())
    .bind(target.item_type_id())
    .bind(target.dashboard_id())
    .bind(base_version)
    .bind(&content)
    .bind(&actor.name)
    .bind(actor.id)
    .fetch_one(&mut *conn)
    .await?;

    // Copy the live charts into the draft
    let live_filter = match target {
        Target::TableDashboard(_) => {
            "item_type_id = $2 AND dashboard_id IS NULL AND draft_id IS NULL"
        }
        Target::Dashboard(_) => "dashboard_id = $2 AND draft_id IS NULL",
        Target::Table(_) => "false",
    };
    sqlx::query(&format!(
        r#"INSERT INTO dashboard_charts (id, item_type_id, dashboard_id, title, kind, config, position,
               created_by_id, created_at, updated_at, draft_id, source_chart_id)
           SELECT gen_random_uuid(), item_type_id, dashboard_id, title, kind, config, position,
                  created_by_id, created_at, updated_at, $1, id
           FROM dashboard_charts WHERE {}"#,
        live_filter
    ))
    .bind(draft.id)
    .bind(target.id())
    .execute(&mut *conn)
    .await?;
    Ok(draft)
}

/// The draft named by `?draft=`, locked, checked to be the actor's editable
/// draft of `target`.
pub async fn editable_draft(
    conn: &mut PgConnection,
    draft_id: Uuid,
    target: Target,
    actor: &Actor,
) -> AppResult<Draft> {
    let draft = draft_for_update(conn, draft_id).await?;
    if draft.target() != target {
        return Err(AppError::NotFound("Draft not found".into()));
    }
    if draft.created_by_id != Some(actor.id) {
        return Err(AppError::Forbidden(format!(
            "This draft is {}'s; only they can change it",
            draft.created_by
        )));
    }
    match draft.state.as_str() {
        STATE_DRAFT => Ok(draft),
        STATE_IN_REVIEW => Err(conflict(
            "DRAFT_IN_REVIEW",
            "This draft is waiting on review; it can't change until it is approved or rejected",
            Some(json!({ "draft_id": draft.id })),
        )),
        _ => Err(conflict(
            "DRAFT_CLOSED",
            "This draft was already published or discarded",
            Some(json!({ "draft_id": draft.id })),
        )),
    }
}

/// Where a design write goes: the actor's draft named by `?draft=`, or live
/// when design approvals are off. 409 `DRAFT_REQUIRED` for a live write while
/// approvals are on.
pub async fn write_scope(
    conn: &mut PgConnection,
    policy: DesignPolicy,
    query: &DraftQuery,
    target: Target,
    actor: &Actor,
) -> AppResult<(ChartScope, Option<Draft>)> {
    match query.draft {
        Some(id) => {
            let draft = editable_draft(conn, id, target, actor).await?;
            Ok((ChartScope::Draft(id), Some(draft)))
        }
        None if policy.approvals => Err(conflict(
            "DRAFT_REQUIRED",
            "Changes go through a draft and approval: open a draft first",
            None,
        )),
        None => Ok((ChartScope::Live, None)),
    }
}

/// Where a design read comes from: the draft named by `?draft=` (anyone may
/// look at an open draft, e.g. reviewers) or live.
pub async fn read_scope(
    conn: &mut PgConnection,
    query: &DraftQuery,
    target: Target,
) -> AppResult<(ChartScope, Option<Draft>)> {
    match query.draft {
        Some(id) => {
            let draft = sqlx::query_as::<_, Draft>(&format!(
                "SELECT {} FROM design_drafts WHERE id = $1",
                DRAFT_COLUMNS
            ))
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?
            .filter(|d| d.target() == target && d.is_open())
            .ok_or_else(|| AppError::NotFound("Draft not found".into()))?;
            Ok((ChartScope::Draft(id), Some(draft)))
        }
        None => Ok((ChartScope::Live, None)),
    }
}

/// Mark a draft as changed (shown as "edited" and used for ordering).
pub async fn touch(conn: &mut PgConnection, draft_id: Uuid) -> AppResult<()> {
    sqlx::query("UPDATE design_drafts SET updated_at = now() WHERE id = $1")
        .bind(draft_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// What callers show next to a draft-aware view.
#[derive(Debug, Serialize)]
pub struct DraftInfo {
    pub id: Uuid,
    pub state: String,
    pub author: String,
    pub author_id: Option<Uuid>,
    pub reject_comment: Option<String>,
    pub rejected_by: Option<String>,
    pub changes: usize,
}

/// Someone's open draft of `target`, for "X is editing a draft" banners.
#[derive(Debug, Serialize)]
pub struct OpenDraftInfo {
    pub id: Uuid,
    pub state: String,
    pub author: String,
    pub author_id: Option<Uuid>,
}

pub async fn open_draft_info(
    conn: &mut PgConnection,
    target: Target,
) -> AppResult<Option<OpenDraftInfo>> {
    Ok(open_for_target(conn, target).await?.map(|d| OpenDraftInfo {
        id: d.id,
        state: d.state,
        author: d.created_by,
        author_id: d.created_by_id,
    }))
}

/// A draft's summary with its change count.
pub async fn draft_info(conn: &mut PgConnection, draft: &Draft) -> AppResult<DraftInfo> {
    let changes = review::changes(conn, draft).await?.len();
    Ok(DraftInfo {
        id: draft.id,
        state: draft.state.clone(),
        author: draft.created_by.clone(),
        author_id: draft.created_by_id,
        reject_comment: draft.reject_comment.clone(),
        rejected_by: draft.rejected_by.clone(),
        changes,
    })
}

/// One draft by id, not locked.
pub async fn draft_for_read(conn: &mut PgConnection, id: Uuid) -> AppResult<Draft> {
    sqlx::query_as::<_, Draft>(&format!(
        "SELECT {} FROM design_drafts WHERE id = $1",
        DRAFT_COLUMNS
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| AppError::NotFound("Draft not found".into()))
}

/// Set keys of a draft's `content` (shallow merge) and mark it changed.
pub async fn merge_content(conn: &mut PgConnection, draft_id: Uuid, patch: Value) -> AppResult<()> {
    sqlx::query(
        "UPDATE design_drafts SET content = content || $2, updated_at = now() WHERE id = $1",
    )
    .bind(draft_id)
    .bind(patch)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// With design approvals on, a shared dashboard can only be deleted by an
/// Approver, its owner (a member, for a group) or, with no owner, the person
/// who made it. The delete is kept in the design audit (proposed and approved
/// by that person).
pub async fn check_can_delete_dashboard(
    conn: &mut PgConnection,
    dashboard_id: Uuid,
    actor: &Actor,
) -> AppResult<()> {
    let (name, owner_user, owner_group, created_by): (
        String,
        Option<Uuid>,
        Option<Uuid>,
        Option<Uuid>,
    ) = sqlx::query_as(
        "SELECT name, owner_user_id, owner_group_id, created_by_id FROM dashboards WHERE id = $1",
    )
    .bind(dashboard_id)
    .fetch_one(&mut *conn)
    .await?;
    let allowed = actor.role == crate::actor::Role::Approver
        || match (owner_user, owner_group) {
            (Some(user), _) => user == actor.id,
            (None, Some(group)) => crate::owners::user_group_ids(conn, actor.id)
                .await?
                .contains(&group),
            (None, None) => created_by == Some(actor.id),
        };
    if !allowed {
        return Err(AppError::Forbidden(
            "Only an approver or the dashboard's owner can delete it".into(),
        ));
    }
    sqlx::query(
        r#"INSERT INTO design_audit (id, target_kind, dashboard_id, target_name, element,
               element_name, action, before, proposed_by, proposed_by_id, approved_by, approved_by_id)
           VALUES ($1, 'dashboard', $2, $3, 'dashboard', $3, 'remove', $4, $5, $6, $5, $6)"#,
    )
    .bind(Uuid::now_v7())
    .bind(dashboard_id)
    .bind(&name)
    .bind(json!({ "name": name }))
    .bind(&actor.name)
    .bind(actor.user_ref())
    .execute(&mut *conn)
    .await?;
    Ok(())
}
