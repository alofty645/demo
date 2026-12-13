//! Reviewing a design draft: the change list, submit, approve/reject through
//! the target's approval flow, discard, and publish (apply to live + design
//! audit rows).

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::PgConnection;
use uuid::Uuid;

use super::{
    conflict, current_version, draft_for_update, lock_target, Draft, Target, STATE_DRAFT,
    STATE_IN_REVIEW,
};
use crate::actor::Actor;
use crate::approvals::{self, FlowStep, Person};
use crate::audit::insert_outbox;
use crate::error::{AppError, AppResult};
use crate::owners::OwnerRef;

pub const ACTION_ADD: &str = "add";
pub const ACTION_CHANGE: &str = "change";
pub const ACTION_REMOVE: &str = "remove";

/// One difference between a draft and live.
#[derive(Debug, Clone, Serialize)]
pub struct Change {
    /// `chart`, `note`, `order`, `name`, `description`, `owner`, `flow`
    /// (tables add `field`, `format_rules`)
    pub element: String,
    /// The live chart id (change/remove), the new chart's id (add), or a
    /// field key; None for whole-target settings
    pub key: Option<String>,
    pub name: String,
    pub action: &'static str,
    pub before: Option<Value>,
    pub after: Option<Value>,
}

/// A shared dashboard's own approval flow, or `None` for the default (any
/// Approver).
pub async fn dashboard_flow(
    conn: &mut PgConnection,
    dashboard_id: Uuid,
) -> AppResult<Option<Vec<FlowStep>>> {
    let rows: Vec<(String, String, Vec<Uuid>, Vec<Uuid>)> = sqlx::query_as(
        "SELECT name, rule, approver_ids, group_ids FROM dashboard_approval_steps \
         WHERE dashboard_id = $1 ORDER BY position",
    )
    .bind(dashboard_id)
    .fetch_all(&mut *conn)
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        rows.into_iter()
            .map(|(name, rule, approver_ids, group_ids)| FlowStep {
                name,
                rule,
                approver_ids,
                group_ids,
            })
            .collect(),
    ))
}

/// Replace a shared dashboard's flow (`None` or empty = default).
pub async fn write_dashboard_flow(
    conn: &mut PgConnection,
    dashboard_id: Uuid,
    steps: &[FlowStep],
) -> AppResult<()> {
    sqlx::query("DELETE FROM dashboard_approval_steps WHERE dashboard_id = $1")
        .bind(dashboard_id)
        .execute(&mut *conn)
        .await?;
    for (i, step) in steps.iter().enumerate() {
        sqlx::query(
            r#"INSERT INTO dashboard_approval_steps (id, dashboard_id, position, name, rule, approver_ids, group_ids)
               VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
        )
        .bind(Uuid::now_v7())
        .bind(dashboard_id)
        .bind(i as i32)
        .bind(&step.name)
        .bind(&step.rule)
        .bind(&step.approver_ids)
        .bind(&step.group_ids)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// The flow that decides changes to `target`: the table's flow for a table and
/// its Dashboard tab, the dashboard's own for a shared dashboard; the default
/// (one step, any Approver) when none is set.
pub async fn flow_for(conn: &mut PgConnection, target: Target) -> AppResult<Vec<FlowStep>> {
    let flow = match target {
        Target::Table(id) | Target::TableDashboard(id) => {
            approvals::configured_flow(conn, id).await?
        }
        Target::Dashboard(id) => dashboard_flow(conn, id).await?,
    };
    Ok(flow
        .filter(|f| !f.is_empty())
        .unwrap_or_else(approvals::default_flow))
}

/// The table or dashboard's name and how the app links to it.
#[derive(Debug, Clone, Serialize)]
pub struct TargetInfo {
    pub kind: &'static str,
    pub name: String,
    pub slug: Option<String>,
    pub icon: Option<String>,
    pub dashboard_id: Option<Uuid>,
}

pub async fn target_info(conn: &mut PgConnection, target: Target) -> AppResult<TargetInfo> {
    match target {
        Target::Table(id) | Target::TableDashboard(id) => {
            let (name, slug, icon): (String, String, String) =
                sqlx::query_as("SELECT name, slug, icon FROM item_types WHERE id = $1")
                    .bind(id)
                    .fetch_one(&mut *conn)
                    .await?;
            Ok(TargetInfo {
                kind: target.kind(),
                name,
                slug: Some(slug),
                icon: Some(icon),
                dashboard_id: None,
            })
        }
        Target::Dashboard(id) => {
            let name: String = sqlx::query_scalar("SELECT name FROM dashboards WHERE id = $1")
                .bind(id)
                .fetch_one(&mut *conn)
                .await?;
            Ok(TargetInfo {
                kind: target.kind(),
                name,
                slug: None,
                icon: None,
                dashboard_id: Some(id),
            })
        }
    }
}

/// SQL filter for the target's live chart rows (`$1` = target id).
fn live_chart_filter(target: Target) -> &'static str {
    match target {
        Target::TableDashboard(_) => {
            "c.item_type_id = $1 AND c.dashboard_id IS NULL AND c.draft_id IS NULL"
        }
        Target::Dashboard(_) => "c.dashboard_id = $1 AND c.draft_id IS NULL",
        Target::Table(_) => "false",
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct ChartRow {
    id: Uuid,
    source_chart_id: Option<Uuid>,
    title: String,
    kind: String,
    config: Value,
    type_slug: String,
    type_name: String,
}

const CHART_ROW_SELECT: &str = "SELECT c.id, c.source_chart_id, c.title, c.kind, c.config, \
     t.slug AS type_slug, t.name AS type_name \
     FROM dashboard_charts c JOIN item_types t ON t.id = c.item_type_id";

impl ChartRow {
    fn element(&self) -> &'static str {
        if self.kind == "note" {
            "note"
        } else {
            "chart"
        }
    }

    fn view(&self) -> Value {
        json!({
            "title": self.title,
            "kind": self.kind,
            "config": self.config,
            "table": { "slug": self.type_slug, "name": self.type_name },
        })
    }

    fn same_content(&self, other: &ChartRow) -> bool {
        self.title == other.title && self.kind == other.kind && self.config == other.config
    }
}

fn display_title(row: &ChartRow) -> String {
    if row.title.trim().is_empty() {
        if row.kind == "note" {
            "Commentary".to_string()
        } else {
            "Untitled chart".to_string()
        }
    } else {
        row.title.clone()
    }
}

/// How a draft differs from live, in the order a reviewer reads it.
pub async fn changes(conn: &mut PgConnection, draft: &Draft) -> AppResult<Vec<Change>> {
    let target = draft.target();
    match target {
        Target::Table(_) => super::table::changes(conn, draft).await,
        Target::TableDashboard(_) | Target::Dashboard(_) => {
            dashboard_changes(conn, draft, target).await
        }
    }
}

async fn dashboard_changes(
    conn: &mut PgConnection,
    draft: &Draft,
    target: Target,
) -> AppResult<Vec<Change>> {
    let live = sqlx::query_as::<_, ChartRow>(&format!(
        "{} WHERE {} ORDER BY c.position, c.created_at",
        CHART_ROW_SELECT,
        live_chart_filter(target)
    ))
    .bind(target.id())
    .fetch_all(&mut *conn)
    .await?;
    let drafted = sqlx::query_as::<_, ChartRow>(&format!(
        "{} WHERE c.draft_id = $1 ORDER BY c.position, c.created_at",
        CHART_ROW_SELECT
    ))
    .bind(draft.id)
    .fetch_all(&mut *conn)
    .await?;

    let live_by_id: HashMap<Uuid, &ChartRow> = live.iter().map(|r| (r.id, r)).collect();
    let mut out = Vec::new();

    if let Target::Dashboard(id) = target {
        settings_changes(conn, draft, id, &mut out).await?;
    }

    for row in &drafted {
        match row.source_chart_id.and_then(|s| live_by_id.get(&s)) {
            Some(before) => {
                if !before.same_content(row) {
                    out.push(Change {
                        element: row.element().to_string(),
                        key: Some(before.id.to_string()),
                        name: display_title(row),
                        action: ACTION_CHANGE,
                        before: Some(before.view()),
                        after: Some(row.view()),
                    });
                }
            }
            None => out.push(Change {
                element: row.element().to_string(),
                key: Some(row.id.to_string()),
                name: display_title(row),
                action: ACTION_ADD,
                before: None,
                after: Some(row.view()),
            }),
        }
    }
    let kept: Vec<Uuid> = drafted.iter().filter_map(|r| r.source_chart_id).collect();
    for row in &live {
        if !kept.contains(&row.id) {
            out.push(Change {
                element: row.element().to_string(),
                key: Some(row.id.to_string()),
                name: display_title(row),
                action: ACTION_REMOVE,
                before: Some(row.view()),
                after: None,
            });
        }
    }

    // Order of the charts both sides keep
    let live_order: Vec<&ChartRow> = live.iter().filter(|r| kept.contains(&r.id)).collect();
    let draft_order: Vec<&ChartRow> = drafted
        .iter()
        .filter(|r| {
            r.source_chart_id
                .is_some_and(|s| live_by_id.contains_key(&s))
        })
        .collect();
    let moved = live_order
        .iter()
        .zip(draft_order.iter())
        .any(|(l, d)| Some(l.id) != d.source_chart_id);
    if moved {
        let titles = |rows: &[&ChartRow]| -> Value {
            json!(rows.iter().map(|r| display_title(r)).collect::<Vec<_>>())
        };
        out.push(Change {
            element: "order".to_string(),
            key: None,
            name: "Chart order".to_string(),
            action: ACTION_CHANGE,
            before: Some(titles(&live_order)),
            after: Some(titles(&draft_order)),
        });
    }
    Ok(out)
}

/// A shared dashboard's live name, description, owner and flow, as JSON in the
/// shape a draft's `content` keeps them.
pub async fn dashboard_settings(conn: &mut PgConnection, dashboard_id: Uuid) -> AppResult<Value> {
    let (name, description, owner_user_id, owner_group_id): (
        String,
        Option<String>,
        Option<Uuid>,
        Option<Uuid>,
    ) = sqlx::query_as(
        "SELECT name, description, owner_user_id, owner_group_id FROM dashboards WHERE id = $1",
    )
    .bind(dashboard_id)
    .fetch_one(&mut *conn)
    .await?;
    let owner = OwnerRef::from_columns(owner_user_id, owner_group_id);
    let flow = dashboard_flow(conn, dashboard_id).await?;
    Ok(json!({ "name": name, "description": description, "owner": owner, "flow": flow }))
}

/// People and groups named in an owner or flow, by name, for review screens.
pub(super) async fn describe_owner(conn: &mut PgConnection, owner: &Value) -> AppResult<Value> {
    let Ok(Some(owner)) = serde_json::from_value::<Option<OwnerRef>>(owner.clone()) else {
        return Ok(Value::Null);
    };
    let name = crate::owners::owner_name(conn, owner).await?;
    Ok(json!({ "kind": owner.kind, "id": owner.id, "name": name }))
}

pub(super) async fn describe_flow(conn: &mut PgConnection, flow: &Value) -> AppResult<Value> {
    let steps: Vec<FlowStep> = serde_json::from_value(flow.clone()).unwrap_or_default();
    if steps.is_empty() {
        return Ok(json!([{ "name": "Approval", "rule": "any", "people": ["Any approver"] }]));
    }
    let mut out = Vec::new();
    for step in &steps {
        let mut people: Vec<String> =
            sqlx::query_scalar("SELECT name FROM users WHERE id = ANY($1) ORDER BY name")
                .bind(&step.approver_ids)
                .fetch_all(&mut *conn)
                .await?;
        let groups: Vec<String> =
            sqlx::query_scalar("SELECT name FROM groups WHERE id = ANY($1) ORDER BY name")
                .bind(&step.group_ids)
                .fetch_all(&mut *conn)
                .await?;
        people.extend(groups);
        if people.is_empty() {
            people.push("Any approver".to_string());
        }
        out.push(json!({ "name": step.name, "rule": step.rule, "people": people }));
    }
    Ok(Value::Array(out))
}

async fn settings_changes(
    conn: &mut PgConnection,
    draft: &Draft,
    dashboard_id: Uuid,
    out: &mut Vec<Change>,
) -> AppResult<()> {
    let live = dashboard_settings(conn, dashboard_id).await?;
    let content = &draft.content;
    for (key, label) in [("name", "Name"), ("description", "Description")] {
        let Some(after) = content.get(key) else {
            continue;
        };
        if *after != live[key] {
            out.push(Change {
                element: key.to_string(),
                key: None,
                name: label.to_string(),
                action: ACTION_CHANGE,
                before: Some(live[key].clone()),
                after: Some(after.clone()),
            });
        }
    }
    if let Some(after) = content.get("owner") {
        if *after != live["owner"] {
            out.push(Change {
                element: "owner".to_string(),
                key: None,
                name: "Owner".to_string(),
                action: ACTION_CHANGE,
                before: Some(describe_owner(conn, &live["owner"]).await?),
                after: Some(describe_owner(conn, after).await?),
            });
        }
    }
    if let Some(after) = content.get("flow") {
        let norm =
            |v: &Value| -> Vec<FlowStep> { serde_json::from_value(v.clone()).unwrap_or_default() };
        if norm(after) != norm(&live["flow"]) {
            out.push(Change {
                element: "flow".to_string(),
                key: None,
                name: "Approval flow".to_string(),
                action: ACTION_CHANGE,
                before: Some(describe_flow(conn, &live["flow"]).await?),
                after: Some(describe_flow(conn, after).await?),
            });
        }
    }
    Ok(())
}

/// People who approved `step` in the draft's current round of review.
async fn step_approvals(conn: &mut PgConnection, draft: &Draft, step: i32) -> AppResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT user_id FROM design_decisions WHERE draft_id = $1 AND step = $2 \
         AND decision = 'approve' AND decided_at >= $3",
    )
    .bind(draft.id)
    .bind(step)
    .bind(draft.submitted_at.unwrap_or(draft.created_at))
    .fetch_all(&mut *conn)
    .await?)
}

/// Who decides the draft's current step, who already approved it, and why
/// `actor` can't decide (None = they can). Not in review = nobody decides.
pub async fn decide_state(
    conn: &mut PgConnection,
    draft: &Draft,
    actor: &Actor,
) -> AppResult<(Vec<Person>, Vec<Uuid>, Option<String>)> {
    if draft.state != STATE_IN_REVIEW {
        return Ok((
            Vec::new(),
            Vec::new(),
            Some("This draft isn't waiting on review.".to_string()),
        ));
    }
    let Some(step) = draft.step().cloned() else {
        return Ok((
            Vec::new(),
            Vec::new(),
            Some("No approval steps.".to_string()),
        ));
    };
    let deciders = approvals::step_deciders(conn, &step, draft.created_by_id).await?;
    let approved = step_approvals(conn, draft, draft.current_step).await?;
    let blocker = approvals::step_blocker(actor, draft.created_by_id, &step, &deciders, &approved);
    Ok((deciders, approved, blocker))
}

/// One notification per recipient about a draft (never to the actor).
#[allow(clippy::too_many_arguments)]
async fn notify_draft(
    conn: &mut PgConnection,
    recipients: &[Uuid],
    kind: &str,
    draft_id: Uuid,
    title: &str,
    body: Option<&str>,
    actor: &Actor,
    now: DateTime<Utc>,
) -> AppResult<()> {
    let mut seen = Vec::new();
    for &user_id in recipients {
        if user_id == actor.id || seen.contains(&user_id) {
            continue;
        }
        seen.push(user_id);
        sqlx::query(
            r#"INSERT INTO notifications (id, user_id, kind, draft_id, title, body, actor_name, created_at)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
        )
        .bind(Uuid::now_v7())
        .bind(user_id)
        .bind(kind)
        .bind(draft_id)
        .bind(title)
        .bind(body)
        .bind(&actor.name)
        .bind(now)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Waiting notifications on a draft stop asking once acted on: the decider's
/// own (`only`) or everyone's.
async fn clear_waiting(
    conn: &mut PgConnection,
    draft_id: Uuid,
    only: Option<Uuid>,
    now: DateTime<Utc>,
) -> AppResult<()> {
    sqlx::query(
        r#"UPDATE notifications SET read_at = $1
           WHERE draft_id = $2 AND kind = 'approval_waiting' AND read_at IS NULL
             AND ($3::uuid IS NULL OR user_id = $3)"#,
    )
    .bind(now)
    .bind(draft_id)
    .bind(only)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

fn what(target: &TargetInfo) -> String {
    match target.kind {
        super::KIND_TABLE => format!("{} table design", target.name),
        super::KIND_TABLE_DASHBOARD => format!("{} dashboard", target.name),
        _ => format!("{} dashboard", target.name),
    }
}

fn changes_phrase(n: usize) -> String {
    if n == 1 {
        "1 change".to_string()
    } else {
        format!("{} changes", n)
    }
}

async fn notify_step(
    conn: &mut PgConnection,
    draft: &Draft,
    step_index: i32,
    target: &TargetInfo,
    count: usize,
    actor: &Actor,
    now: DateTime<Utc>,
) -> AppResult<()> {
    let steps = draft.steps();
    let Some(step) = steps.get(step_index as usize) else {
        return Ok(());
    };
    let deciders = approvals::step_deciders(conn, step, draft.created_by_id).await?;
    let ids: Vec<Uuid> = deciders.iter().map(|p| p.id).collect();
    let title = format!("{} wants to change the {}", draft.created_by, what(target));
    let body = if steps.len() > 1 {
        format!(
            "{} · step {} of {}, {}",
            changes_phrase(count),
            step_index + 1,
            steps.len(),
            step.name
        )
    } else {
        changes_phrase(count)
    };
    notify_draft(
        conn,
        &ids,
        approvals::NOTIFY_WAITING,
        draft.id,
        &title,
        Some(&body),
        actor,
        now,
    )
    .await
}

/// Send the author's draft for review through the target's flow.
pub async fn submit(
    conn: &mut PgConnection,
    draft_id: Uuid,
    actor: &Actor,
    note: Option<String>,
) -> AppResult<Draft> {
    let draft = draft_for_update(conn, draft_id).await?;
    if draft.created_by_id != Some(actor.id) {
        return Err(AppError::Forbidden(format!(
            "This draft is {}'s; only they can submit it",
            draft.created_by
        )));
    }
    if draft.state != STATE_DRAFT {
        return Err(conflict(
            if draft.state == STATE_IN_REVIEW {
                "DRAFT_IN_REVIEW"
            } else {
                "DRAFT_CLOSED"
            },
            "Only a draft can be submitted",
            Some(json!({ "draft_id": draft.id })),
        ));
    }
    let list = changes(conn, &draft).await?;
    if list.is_empty() {
        return Err(conflict(
            "NO_CHANGES",
            "This draft doesn't change anything yet",
            None,
        ));
    }
    if let Some(problem) = list.iter().find(|c| c.element == "problem") {
        return Err(conflict(
            "DRAFT_PROBLEM",
            problem.name.clone(),
            Some(json!({ "draft_id": draft.id })),
        ));
    }
    let target = draft.target();
    let steps = flow_for(conn, target).await?;
    for step in &steps {
        if approvals::step_deciders(conn, step, draft.created_by_id)
            .await?
            .is_empty()
        {
            return Err(AppError::Conflict(format!(
                "Nobody but you can decide \"{}\"; ask for the approval flow to name someone else",
                step.name
            )));
        }
    }
    let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    if note.as_ref().is_some_and(|n| n.chars().count() > 2000) {
        return Err(AppError::field(
            "note",
            "Keep the note under 2000 characters",
        ));
    }
    let now = Utc::now();
    let draft = sqlx::query_as::<_, Draft>(&format!(
        r#"UPDATE design_drafts SET state = 'in_review', steps = $2, current_step = 0, note = $3,
               submitted_at = $4, updated_at = $4, reject_comment = NULL, rejected_by = NULL
           WHERE id = $1 RETURNING {}"#,
        super::DRAFT_COLUMNS
    ))
    .bind(draft.id)
    .bind(sqlx::types::Json(&steps))
    .bind(&note)
    .bind(now)
    .fetch_one(&mut *conn)
    .await?;
    let info = target_info(conn, target).await?;
    notify_step(conn, &draft, 0, &info, list.len(), actor, now).await?;
    insert_outbox(
        conn,
        "design_draft",
        draft.id,
        "DESIGN_SUBMITTED",
        json!({ "target": info, "changes": list.len(), "submitted_by": actor.name }),
    )
    .await?;
    Ok(draft)
}

async fn insert_decision(
    conn: &mut PgConnection,
    draft: &Draft,
    actor: &Actor,
    decision: &str,
    comment: Option<&str>,
    now: DateTime<Utc>,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO design_decisions (id, draft_id, step, user_id, decision, comment, decided_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
    )
    .bind(Uuid::now_v7())
    .bind(draft.id)
    .bind(draft.current_step)
    .bind(actor.id)
    .bind(decision)
    .bind(comment)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

fn not_in_review(draft: &Draft) -> AppError {
    conflict(
        "DRAFT_NOT_IN_REVIEW",
        "This draft isn't waiting on review",
        Some(json!({ "draft_id": draft.id, "state": draft.state })),
    )
}

/// Approve the current step; the last step publishes. Returns the draft as it
/// is afterwards.
pub async fn approve(
    conn: &mut PgConnection,
    draft_id: Uuid,
    actor: &Actor,
    comment: Option<String>,
) -> AppResult<Draft> {
    let draft = draft_for_update(conn, draft_id).await?;
    if draft.state != STATE_IN_REVIEW {
        return Err(not_in_review(&draft));
    }
    let (deciders, mut approved, blocker) = decide_state(conn, &draft, actor).await?;
    if let Some(reason) = blocker {
        return Err(AppError::Forbidden(reason));
    }
    let now = Utc::now();
    let comment = comment
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty());
    insert_decision(conn, &draft, actor, "approve", comment.as_deref(), now).await?;
    clear_waiting(conn, draft.id, Some(actor.id), now).await?;
    approved.push(actor.id);
    let step = draft
        .step()
        .cloned()
        .unwrap_or_else(|| approvals::default_flow().remove(0));
    if !approvals::step_complete(&step, &deciders, &approved) {
        touch_updated(conn, draft.id, now).await?;
        return draft_for_update(conn, draft.id).await;
    }
    clear_waiting(conn, draft.id, None, now).await?;
    let last = draft.current_step as usize + 1 >= draft.steps().len();
    if last {
        publish(conn, &draft, actor).await?;
    } else {
        let next = draft.current_step + 1;
        sqlx::query("UPDATE design_drafts SET current_step = $2, updated_at = $3 WHERE id = $1")
            .bind(draft.id)
            .bind(next)
            .bind(now)
            .execute(&mut *conn)
            .await?;
        let moved = draft_for_update(conn, draft.id).await?;
        let info = target_info(conn, moved.target()).await?;
        let count = changes(conn, &moved).await?.len();
        notify_step(conn, &moved, next, &info, count, actor, now).await?;
        if let Some(author) = moved.created_by_id {
            notify_draft(
                conn,
                &[author],
                approvals::NOTIFY_PROGRESS,
                moved.id,
                &format!("{} approved \"{}\"", actor.name, step.name),
                Some(&format!("Your change to the {} moves on", what(&info))),
                actor,
                now,
            )
            .await?;
        }
    }
    draft_for_update(conn, draft.id).await
}

async fn touch_updated(conn: &mut PgConnection, id: Uuid, now: DateTime<Utc>) -> AppResult<()> {
    sqlx::query("UPDATE design_drafts SET updated_at = $2 WHERE id = $1")
        .bind(id)
        .bind(now)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Reject: back to the author as a draft, with the comment.
pub async fn reject(
    conn: &mut PgConnection,
    draft_id: Uuid,
    actor: &Actor,
    comment: String,
) -> AppResult<Draft> {
    let comment = comment.trim().to_string();
    if comment.is_empty() {
        return Err(AppError::field(
            "comment",
            "Say why, so the author can fix it",
        ));
    }
    let draft = draft_for_update(conn, draft_id).await?;
    if draft.state != STATE_IN_REVIEW {
        return Err(not_in_review(&draft));
    }
    let (deciders, _, blocker) = decide_state(conn, &draft, actor).await?;
    // Someone who already approved this step may still reject it
    if blocker.is_some() && !deciders.iter().any(|d| d.id == actor.id) {
        return Err(AppError::Forbidden(blocker.unwrap_or_default()));
    }
    let now = Utc::now();
    insert_decision(conn, &draft, actor, "reject", Some(&comment), now).await?;
    clear_waiting(conn, draft.id, None, now).await?;
    let updated = sqlx::query_as::<_, Draft>(&format!(
        r#"UPDATE design_drafts SET state = 'draft', steps = NULL, current_step = 0,
               reject_comment = $2, rejected_by = $3, updated_at = $4
           WHERE id = $1 RETURNING {}"#,
        super::DRAFT_COLUMNS
    ))
    .bind(draft.id)
    .bind(&comment)
    .bind(&actor.name)
    .bind(now)
    .fetch_one(&mut *conn)
    .await?;
    let info = target_info(conn, draft.target()).await?;
    if let Some(author) = draft.created_by_id {
        notify_draft(
            conn,
            &[author],
            approvals::NOTIFY_REJECTED,
            draft.id,
            &format!("{} rejected your change to the {}", actor.name, what(&info)),
            Some(&comment),
            actor,
            now,
        )
        .await?;
    }
    insert_outbox(
        conn,
        "design_draft",
        draft.id,
        "DESIGN_REJECTED",
        json!({ "target": info, "rejected_by": actor.name, "comment": comment }),
    )
    .await?;
    Ok(updated)
}

/// Throw a draft away (author only, not while in review).
pub async fn discard(conn: &mut PgConnection, draft_id: Uuid, actor: &Actor) -> AppResult<()> {
    let draft = draft_for_update(conn, draft_id).await?;
    if draft.created_by_id != Some(actor.id) {
        return Err(AppError::Forbidden(format!(
            "This draft is {}'s; only they can discard it",
            draft.created_by
        )));
    }
    if draft.state != STATE_DRAFT {
        return Err(conflict(
            if draft.state == STATE_IN_REVIEW {
                "DRAFT_IN_REVIEW"
            } else {
                "DRAFT_CLOSED"
            },
            "Only a draft that isn't in review can be discarded",
            Some(json!({ "draft_id": draft.id })),
        ));
    }
    sqlx::query("DELETE FROM dashboard_charts WHERE draft_id = $1")
        .bind(draft.id)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "UPDATE design_drafts SET state = 'discarded', closed_at = now(), updated_at = now() WHERE id = $1",
    )
    .bind(draft.id)
    .execute(&mut *conn)
    .await?;
    insert_outbox(
        conn,
        "design_draft",
        draft.id,
        "DESIGN_DISCARDED",
        json!({ "target_kind": draft.target_kind, "discarded_by": actor.name }),
    )
    .await?;
    Ok(())
}

/// Apply an approved draft to live: charts by `source_chart_id`, then the
/// settings in `content`; note versions, one `design_audit` row per change,
/// version bump, outbox. 409 `DRAFT_STALE` when live moved on since the draft
/// opened.
pub async fn publish(conn: &mut PgConnection, draft: &Draft, approver: &Actor) -> AppResult<()> {
    let target = draft.target();
    lock_target(conn, target).await?;
    let version = current_version(conn, target).await?;
    if version != draft.base_version {
        return Err(conflict(
            "DRAFT_STALE",
            "This was changed by another publish after the draft was opened; discard it and start again",
            Some(json!({ "draft_id": draft.id, "base_version": draft.base_version, "current_version": version })),
        ));
    }
    let list = match target {
        Target::Table(_) => super::table::changes_strict(conn, draft).await?,
        _ => changes(conn, draft).await?,
    };
    let info = target_info(conn, target).await?;
    let now = Utc::now();

    match target {
        Target::TableDashboard(_) | Target::Dashboard(_) => {
            apply_dashboard(conn, draft, target, &list).await?;
        }
        Target::Table(_) => super::table::replay(conn, draft).await?,
    }

    // Notes keep who wrote which words: the author, saved at publish
    for change in &list {
        if change.element != "note" || change.action == ACTION_REMOVE {
            continue;
        }
        let (Some(key), Some(after)) = (&change.key, &change.after) else {
            continue;
        };
        let Ok(chart_id) = key.parse::<Uuid>() else {
            continue;
        };
        crate::routes::dashboards::notes::record_version_by(
            conn,
            chart_id,
            after["title"].as_str().unwrap_or(""),
            &after["config"],
            &draft.created_by,
            draft.created_by_id,
        )
        .await?;
    }

    let target_name = match target {
        Target::Dashboard(id) => {
            sqlx::query_scalar::<_, String>("SELECT name FROM dashboards WHERE id = $1")
                .bind(id)
                .fetch_one(&mut *conn)
                .await?
        }
        _ => info.name.clone(),
    };
    for change in &list {
        sqlx::query(
            r#"INSERT INTO design_audit (id, draft_id, target_kind, item_type_id, dashboard_id,
                   target_name, element, element_key, element_name, action, before, after,
                   proposed_by, proposed_by_id, approved_by, approved_by_id, published_at)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)"#,
        )
        .bind(Uuid::now_v7())
        .bind(draft.id)
        .bind(&draft.target_kind)
        .bind(draft.item_type_id)
        .bind(draft.dashboard_id)
        .bind(&target_name)
        .bind(&change.element)
        .bind(&change.key)
        .bind(&change.name)
        .bind(change.action)
        .bind(&change.before)
        .bind(&change.after)
        .bind(&draft.created_by)
        .bind(draft.created_by_id)
        .bind(&approver.name)
        .bind(approver.user_ref())
        .bind(now)
        .execute(&mut *conn)
        .await?;
    }

    let bump = match target {
        Target::Table(_) => "UPDATE item_types SET design_version = design_version + 1 WHERE id = $1",
        Target::TableDashboard(_) => {
            "UPDATE item_types SET dashboard_version = dashboard_version + 1 WHERE id = $1"
        }
        Target::Dashboard(_) => {
            "UPDATE dashboards SET design_version = design_version + 1, updated_at = now() WHERE id = $1"
        }
    };
    sqlx::query(bump)
        .bind(target.id())
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "UPDATE design_drafts SET state = 'published', closed_at = $2, updated_at = $2 WHERE id = $1",
    )
    .bind(draft.id)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    insert_outbox(
        conn,
        "design_draft",
        draft.id,
        "DESIGN_PUBLISHED",
        json!({
            "target": info,
            "changes": list,
            "proposed_by": draft.created_by,
            "approved_by": approver.name,
        }),
    )
    .await?;
    if let Some(author) = draft.created_by_id {
        notify_draft(
            conn,
            &[author],
            approvals::NOTIFY_APPROVED,
            draft.id,
            &format!("Your change to the {} is live", what(&info)),
            Some(&format!(
                "{} approved {}",
                approver.name,
                changes_phrase(list.len())
            )),
            approver,
            now,
        )
        .await?;
    }
    Ok(())
}

async fn apply_dashboard(
    conn: &mut PgConnection,
    draft: &Draft,
    target: Target,
    list: &[Change],
) -> AppResult<()> {
    // Kept charts take the draft's content and position
    sqlx::query(
        r#"UPDATE dashboard_charts l
           SET title = d.title, kind = d.kind, config = d.config, position = d.position,
               updated_at = CASE WHEN l.title IS DISTINCT FROM d.title OR l.kind IS DISTINCT FROM d.kind
                                      OR l.config IS DISTINCT FROM d.config
                                 THEN now() ELSE l.updated_at END
           FROM dashboard_charts d
           WHERE d.draft_id = $1 AND d.source_chart_id = l.id AND l.draft_id IS NULL"#,
    )
    .bind(draft.id)
    .execute(&mut *conn)
    .await?;
    // Live charts the draft dropped
    sqlx::query(&format!(
        "DELETE FROM dashboard_charts c WHERE {} AND NOT EXISTS \
         (SELECT 1 FROM dashboard_charts d WHERE d.draft_id = $2 AND d.source_chart_id = c.id)",
        live_chart_filter(target)
    ))
    .bind(target.id())
    .bind(draft.id)
    .execute(&mut *conn)
    .await?;
    // New charts become live rows (they keep their id)
    sqlx::query(
        r#"UPDATE dashboard_charts d SET draft_id = NULL, source_chart_id = NULL
           WHERE d.draft_id = $1 AND (d.source_chart_id IS NULL OR NOT EXISTS
               (SELECT 1 FROM dashboard_charts l WHERE l.id = d.source_chart_id AND l.draft_id IS NULL))"#,
    )
    .bind(draft.id)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM dashboard_charts WHERE draft_id = $1")
        .bind(draft.id)
        .execute(&mut *conn)
        .await?;

    if let Target::Dashboard(id) = target {
        let content = &draft.content;
        if list.iter().any(|c| c.element == "name") {
            let name = content["name"].as_str().unwrap_or_default();
            let taken: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM dashboards WHERE lower(name) = lower($1) AND id <> $2)",
            )
            .bind(name)
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
            if taken {
                return Err(AppError::Conflict(format!(
                    "Another dashboard is now called \"{}\"; rename it in the draft",
                    name
                )));
            }
            sqlx::query("UPDATE dashboards SET name = $2 WHERE id = $1")
                .bind(id)
                .bind(name)
                .execute(&mut *conn)
                .await?;
        }
        if list.iter().any(|c| c.element == "description") {
            sqlx::query("UPDATE dashboards SET description = $2 WHERE id = $1")
                .bind(id)
                .bind(content["description"].as_str())
                .execute(&mut *conn)
                .await?;
        }
        if list.iter().any(|c| c.element == "owner") {
            let owner: Option<OwnerRef> =
                serde_json::from_value(content["owner"].clone()).unwrap_or(None);
            let (user, group) = OwnerRef::columns(owner);
            sqlx::query(
                "UPDATE dashboards SET owner_user_id = $2, owner_group_id = $3 WHERE id = $1",
            )
            .bind(id)
            .bind(user)
            .bind(group)
            .execute(&mut *conn)
            .await?;
        }
        if list.iter().any(|c| c.element == "flow") {
            let steps: Vec<FlowStep> =
                serde_json::from_value(content["flow"].clone()).unwrap_or_default();
            write_dashboard_flow(conn, id, &steps).await?;
        }
    }
    Ok(())
}
