//! Approval flows: a table's ordered steps, the request a submission opens,
//! who may decide each step, and in-app notifications. Route handlers own the
//! transaction; everything here runs on the caller's connection.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::actor::{Actor, Role};
use crate::error::{AppError, AppResult};

pub const RULE_ANY: &str = "any";
pub const RULE_ALL: &str = "all";
pub const MAX_STEPS: usize = 6;

/// One step of a flow, as configured and as copied into a request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlowStep {
    pub name: String,
    /// `any`: one approval completes the step; `all`: every named approver
    pub rule: String,
    /// Named approvers; with no groups either, anyone with the Approver role
    #[serde(default)]
    pub approver_ids: Vec<Uuid>,
    /// Groups whose current members may decide the step
    #[serde(default)]
    pub group_ids: Vec<Uuid>,
}

impl FlowStep {
    /// Nobody named: anyone with the Approver role decides.
    pub fn is_open_to_approvers(&self) -> bool {
        self.approver_ids.is_empty() && self.group_ids.is_empty()
    }
}

/// The flow a table uses when nobody has configured one: one step, any approver.
pub fn default_flow() -> Vec<FlowStep> {
    vec![FlowStep {
        name: "Approval".to_string(),
        rule: RULE_ANY.to_string(),
        approver_ids: Vec::new(),
        group_ids: Vec::new(),
    }]
}

/// The table's configured steps, or `None` when it uses the default flow.
pub async fn configured_flow(
    conn: &mut PgConnection,
    item_type_id: Uuid,
) -> AppResult<Option<Vec<FlowStep>>> {
    let rows: Vec<(String, String, Vec<Uuid>, Vec<Uuid>)> = sqlx::query_as(
        "SELECT name, rule, approver_ids, group_ids FROM approval_steps WHERE item_type_id = $1 ORDER BY position",
    )
    .bind(item_type_id)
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

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ApprovalRequest {
    pub id: Uuid,
    pub item_id: Uuid,
    pub status: String,
    pub steps: sqlx::types::Json<Vec<FlowStep>>,
    pub current_step: i32,
    pub submitted_by: String,
    pub submitted_by_id: Option<Uuid>,
    pub submitted_at: DateTime<Utc>,
    pub note: Option<String>,
    pub closed_at: Option<DateTime<Utc>>,
}

pub const REQUEST_COLUMNS: &str = "id, item_id, status, steps, current_step, submitted_by, \
     submitted_by_id, submitted_at, note, closed_at";

impl ApprovalRequest {
    pub fn step(&self) -> &FlowStep {
        let i = (self.current_step.max(0) as usize).min(self.steps.len().saturating_sub(1));
        &self.steps[i]
    }

    pub fn is_last_step(&self) -> bool {
        self.current_step as usize + 1 >= self.steps.len()
    }
}

/// The open request of a record, locked for the decision. 409 when there is none.
pub async fn pending_request_for_update(
    conn: &mut PgConnection,
    item_id: Uuid,
) -> AppResult<ApprovalRequest> {
    sqlx::query_as::<_, ApprovalRequest>(&format!(
        "SELECT {} FROM approval_requests WHERE item_id = $1 AND status = 'pending' FOR UPDATE",
        REQUEST_COLUMNS
    ))
    .bind(item_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| AppError::Conflict("This record has no approval in progress".to_string()))
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Person {
    pub id: Uuid,
    pub name: String,
}

/// Who can decide a step: its named approvers plus the current members of its
/// groups, or every Approver when nobody is named; never the person who
/// submitted.
pub async fn step_deciders(
    conn: &mut PgConnection,
    step: &FlowStep,
    submitter: Option<Uuid>,
) -> AppResult<Vec<Person>> {
    let people = if step.is_open_to_approvers() {
        sqlx::query_as::<_, Person>(
            "SELECT id, name FROM users WHERE role = 'Approver' ORDER BY name",
        )
        .fetch_all(&mut *conn)
        .await?
    } else {
        let mut people = sqlx::query_as::<_, Person>(
            "SELECT id, name FROM users WHERE id = ANY($1) ORDER BY array_position($1, id)",
        )
        .bind(&step.approver_ids)
        .fetch_all(&mut *conn)
        .await?;
        let members = sqlx::query_as::<_, Person>(
            r#"SELECT DISTINCT u.id, u.name FROM group_members m JOIN users u ON u.id = m.user_id
               WHERE m.group_id = ANY($1) ORDER BY u.name, u.id"#,
        )
        .bind(&step.group_ids)
        .fetch_all(&mut *conn)
        .await?;
        for member in members {
            if !people.iter().any(|p| p.id == member.id) {
                people.push(member);
            }
        }
        people
    };
    Ok(people
        .into_iter()
        .filter(|p| Some(p.id) != submitter)
        .collect())
}

/// Who has approved one step of a request so far.
pub async fn step_approvals(
    conn: &mut PgConnection,
    request_id: Uuid,
    step: i32,
) -> AppResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT user_id FROM approval_decisions WHERE request_id = $1 AND step = $2 AND decision = 'approve'",
    )
    .bind(request_id)
    .bind(step)
    .fetch_all(&mut *conn)
    .await?)
}

/// Done when one decider approved (`any`) or every decider did (`all`).
pub fn step_complete(step: &FlowStep, deciders: &[Person], approved: &[Uuid]) -> bool {
    if step.rule == RULE_ALL {
        deciders.iter().all(|d| approved.contains(&d.id))
    } else {
        !approved.is_empty()
    }
}

/// Deciders who still have to approve the current step.
pub fn still_waiting_on(step: &FlowStep, deciders: &[Person], approved: &[Uuid]) -> Vec<Person> {
    if step_complete(step, deciders, approved) {
        return Vec::new();
    }
    deciders
        .iter()
        .filter(|d| !approved.contains(&d.id))
        .cloned()
        .collect()
}

/// Why `actor` can't decide the current step, or `None` when they can.
pub fn decide_blocker(
    actor: &Actor,
    request: &ApprovalRequest,
    deciders: &[Person],
    approved: &[Uuid],
) -> Option<String> {
    step_blocker(
        actor,
        request.submitted_by_id,
        request.step(),
        deciders,
        approved,
    )
}

/// Why `actor` can't decide `step` of something `submitter` sent for
/// approval (a record or a design draft), or `None` when they can.
pub fn step_blocker(
    actor: &Actor,
    submitter: Option<Uuid>,
    step: &FlowStep,
    deciders: &[Person],
    approved: &[Uuid],
) -> Option<String> {
    if submitter == Some(actor.id) {
        return Some("You can't approve your own submission.".to_string());
    }
    if approved.contains(&actor.id) {
        let waiting = still_waiting_on(step, deciders, approved);
        let rest: Vec<&str> = waiting.iter().map(|p| p.name.as_str()).collect();
        return Some(format!(
            "You've already approved \"{}\"; it is waiting on {}.",
            step.name,
            join_names(&rest)
        ));
    }
    if deciders.iter().any(|d| d.id == actor.id) {
        return None;
    }
    if step.is_open_to_approvers() && actor.role != Role::Approver {
        return Some("Only approvers can approve.".to_string());
    }
    let names: Vec<&str> = deciders.iter().map(|p| p.name.as_str()).collect();
    Some(format!(
        "\"{}\" is for {} to decide.",
        step.name,
        join_names(&names)
    ))
}

/// "A", "A or B", "A, B or C" (`or`); `and` for all-of steps.
pub fn join_names_with(names: &[&str], word: &str) -> String {
    match names {
        [] => "nobody".to_string(),
        [one] => one.to_string(),
        _ => format!(
            "{} {} {}",
            names[..names.len() - 1].join(", "),
            word,
            names[names.len() - 1]
        ),
    }
}

fn join_names(names: &[&str]) -> String {
    join_names_with(names, "and")
}

pub fn step_label(request: &ApprovalRequest) -> String {
    if request.steps.len() == 1 {
        request.step().name.clone()
    } else {
        format!(
            "step {} of {}, {}",
            request.current_step + 1,
            request.steps.len(),
            request.step().name
        )
    }
}

pub async fn insert_decision(
    conn: &mut PgConnection,
    request: &ApprovalRequest,
    actor: &Actor,
    decision: &str,
    comment: Option<&str>,
    now: DateTime<Utc>,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO approval_decisions (id, request_id, step, user_id, user_name, decision, comment, decided_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
    )
    .bind(Uuid::now_v7())
    .bind(request.id)
    .bind(request.current_step)
    .bind(actor.id)
    .bind(&actor.name)
    .bind(decision)
    .bind(comment)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Every decision of these requests, oldest first, grouped by request.
pub async fn decisions_for(
    conn: &mut PgConnection,
    request_ids: &[Uuid],
) -> AppResult<HashMap<Uuid, Vec<Decision>>> {
    let rows = sqlx::query_as::<_, Decision>(
        r#"SELECT request_id, step, user_id, user_name, decision, comment, decided_at
           FROM approval_decisions WHERE request_id = ANY($1)
           ORDER BY decided_at, id"#,
    )
    .bind(request_ids)
    .fetch_all(&mut *conn)
    .await?;
    let mut out: HashMap<Uuid, Vec<Decision>> = HashMap::new();
    for row in rows {
        out.entry(row.request_id).or_default().push(row);
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Decision {
    #[serde(skip)]
    pub request_id: Uuid,
    pub step: i32,
    pub user_id: Uuid,
    pub user_name: String,
    pub decision: String,
    pub comment: Option<String>,
    pub decided_at: DateTime<Utc>,
}

// ---------------------------------------------------------------- Notifications

pub const NOTIFY_WAITING: &str = "approval_waiting";
pub const NOTIFY_PROGRESS: &str = "approval_progress";
pub const NOTIFY_APPROVED: &str = "approved";
pub const NOTIFY_REJECTED: &str = "rejected";
pub const NOTIFY_SUSPECT: &str = "suspect";

/// One notification per recipient, written in the caller's transaction. The
/// actor never gets a notification about their own action.
#[allow(clippy::too_many_arguments)]
pub async fn notify(
    conn: &mut PgConnection,
    recipients: &[Uuid],
    kind: &str,
    item_id: Option<Uuid>,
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
            r#"INSERT INTO notifications (id, user_id, kind, item_id, title, body, actor_name, created_at)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
        )
        .bind(Uuid::now_v7())
        .bind(user_id)
        .bind(kind)
        .bind(item_id)
        .bind(title)
        .bind(body)
        .bind(&actor.name)
        .bind(now)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Waiting-for-approval notifications on a record stop asking once acted on:
/// the decider's own (`only`), or everyone's when the step moved on.
pub async fn clear_waiting(
    conn: &mut PgConnection,
    item_id: Uuid,
    only: Option<Uuid>,
    now: DateTime<Utc>,
) -> AppResult<()> {
    sqlx::query(
        r#"UPDATE notifications SET read_at = $1
           WHERE item_id = $2 AND kind = 'approval_waiting' AND read_at IS NULL
             AND ($3::uuid IS NULL OR user_id = $3)"#,
    )
    .bind(now)
    .bind(item_id)
    .bind(only)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(n: u128, name: &str) -> Person {
        Person {
            id: Uuid::from_u128(n),
            name: name.to_string(),
        }
    }

    #[test]
    fn any_and_all_rules() {
        let a = person(1, "A");
        let b = person(2, "B");
        let deciders = vec![a.clone(), b.clone()];
        let any = FlowStep {
            name: "x".into(),
            rule: RULE_ANY.into(),
            approver_ids: vec![],
            group_ids: vec![],
        };
        let all = FlowStep {
            rule: RULE_ALL.into(),
            ..any.clone()
        };
        assert!(!step_complete(&any, &deciders, &[]));
        assert!(step_complete(&any, &deciders, &[a.id]));
        assert!(!step_complete(&all, &deciders, &[a.id]));
        assert!(step_complete(&all, &deciders, &[a.id, b.id]));
        assert_eq!(still_waiting_on(&all, &deciders, &[a.id]).len(), 1);
    }

    #[test]
    fn names_join() {
        assert_eq!(join_names_with(&["A"], "or"), "A");
        assert_eq!(join_names_with(&["A", "B"], "or"), "A or B");
        assert_eq!(join_names_with(&["A", "B", "C"], "and"), "A, B and C");
    }
}
