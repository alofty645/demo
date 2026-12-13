//! Approval flow builder: each table's ordered approval steps.
//!
//! - `GET /api/approval-flows`: every table's flow
//! - `GET /api/item-types/{slug}/approval-flow`: one table's flow
//! - `PUT /api/item-types/{slug}/approval-flow` `{ steps }`: replace it (approvers only);
//!   no steps = back to the default flow

use axum::{
    extract::{Path, Query, State},
    Extension, Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::actor::{Actor, Role};
use crate::approvals::{self, FlowStep, Person, MAX_STEPS, RULE_ALL, RULE_ANY};
use crate::audit::insert_outbox;
use crate::design::table::{self, TableOp};
use crate::design::{DesignPolicy, DraftParam};
use crate::error::{AppError, AppResult};
use crate::models::*;

#[derive(Debug, Serialize)]
pub struct FlowStepView {
    pub name: String,
    pub rule: String,
    pub approver_ids: Vec<Uuid>,
    pub group_ids: Vec<Uuid>,
    /// The named groups, by name
    pub groups: Vec<Person>,
    /// Who decides: named approvers and group members, or every Approver
    /// when nobody is named
    pub approvers: Vec<Person>,
}

#[derive(Debug, Serialize)]
pub struct ApprovalFlow {
    pub type_slug: String,
    pub type_name: String,
    pub type_icon: String,
    /// No steps configured: one step, any approver
    pub is_default: bool,
    pub steps: Vec<FlowStepView>,
    /// Records of this table waiting for approval now (they keep the flow
    /// they were submitted with)
    pub in_review: i64,
    pub updated_at: Option<DateTime<Utc>>,
    pub updated_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowInput {
    pub steps: Vec<FlowStepInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowStepInput {
    pub name: String,
    #[serde(default)]
    pub rule: Option<String>,
    #[serde(default)]
    pub approver_ids: Vec<Uuid>,
    #[serde(default)]
    pub group_ids: Vec<Uuid>,
}

async fn flow_view(conn: &mut PgConnection, item_type: &ItemType) -> AppResult<ApprovalFlow> {
    let configured = approvals::configured_flow(conn, item_type.id).await?;
    let is_default = configured.is_none();
    let steps = configured.unwrap_or_else(approvals::default_flow);
    let views = step_views(conn, steps).await?;
    let (updated_at, updated_by, in_review): (Option<DateTime<Utc>>, Option<String>, i64) =
        sqlx::query_as(
            r#"SELECT t.approval_flow_updated_at, t.approval_flow_updated_by,
                      (SELECT COUNT(*) FROM items i WHERE i.item_type_id = t.id AND i.lifecycle_state = 'InReview')
               FROM item_types t WHERE t.id = $1"#,
        )
        .bind(item_type.id)
        .fetch_one(&mut *conn)
        .await?;
    Ok(ApprovalFlow {
        type_slug: item_type.slug.clone(),
        type_name: item_type.name.clone(),
        type_icon: item_type.icon.clone(),
        is_default,
        steps: views,
        in_review,
        updated_at,
        updated_by,
    })
}

/// Steps with who decides each, for flow screens.
pub async fn step_views(
    conn: &mut PgConnection,
    steps: Vec<FlowStep>,
) -> AppResult<Vec<FlowStepView>> {
    let mut views = Vec::with_capacity(steps.len());
    for step in steps {
        let approvers = approvals::step_deciders(conn, &step, None).await?;
        let groups = sqlx::query_as::<_, Person>(
            "SELECT id, name FROM groups WHERE id = ANY($1) ORDER BY array_position($1, id)",
        )
        .bind(&step.group_ids)
        .fetch_all(&mut *conn)
        .await?;
        views.push(FlowStepView {
            name: step.name,
            rule: step.rule,
            approver_ids: step.approver_ids,
            group_ids: step.group_ids,
            groups,
            approvers,
        });
    }
    Ok(views)
}

async fn type_by_slug(conn: &mut PgConnection, slug: &str) -> AppResult<ItemType> {
    sqlx::query_as::<_, ItemType>(&format!(
        "SELECT {} FROM item_types WHERE slug = $1",
        ITEM_TYPE_COLUMNS
    ))
    .bind(slug)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("Table '{}' not found", slug)))
}

pub async fn list_flows(State(pool): State<PgPool>) -> AppResult<Json<Vec<ApprovalFlow>>> {
    let mut conn = pool.acquire().await?;
    let types = sqlx::query_as::<_, ItemType>(&format!(
        "SELECT {} FROM item_types WHERE NOT is_external ORDER BY name",
        ITEM_TYPE_COLUMNS
    ))
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(types.len());
    for t in &types {
        out.push(flow_view(&mut conn, t).await?);
    }
    Ok(Json(out))
}

/// `GET /api/item-types/{slug}/approval-flow` (`?draft=` shows a table design
/// draft's flow)
pub async fn get_flow(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(dq): DraftParam,
) -> AppResult<Json<ApprovalFlow>> {
    let mut tx = pool.begin().await?;
    let item_type = type_by_slug(&mut tx, &slug).await?;
    table::apply_read_draft(&mut tx, &dq, item_type.id).await?;
    let view = flow_view(&mut tx, &item_type).await?;
    tx.rollback().await?;
    Ok(Json(view))
}

/// `PUT /api/item-types/{slug}/approval-flow` (approvers only). With design
/// approvals on it goes into a table design draft, decided by the flow in
/// force now.
pub async fn put_flow(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    Path(slug): Path<String>,
    Query(dq): DraftParam,
    actor: Actor,
    Json(input): Json<FlowInput>,
) -> AppResult<Json<ApprovalFlow>> {
    if actor.role != Role::Approver {
        return Err(AppError::Forbidden(
            "Only approvers can change approval flows.".to_string(),
        ));
    }
    let item_type = {
        let mut conn = pool.acquire().await?;
        type_by_slug(&mut conn, &slug).await?
    };
    let op = TableOp::Flow { input };
    table::write(&pool, policy, &dq, item_type.id, &actor, op).await?;
    // Read back the same way GET does
    let mut tx = pool.begin().await?;
    table::apply_read_draft(&mut tx, &dq, item_type.id).await?;
    let view = flow_view(&mut tx, &item_type).await?;
    tx.rollback().await?;
    Ok(Json(view))
}

/// Replace a table's flow (in the caller's transaction); no role check.
pub(crate) async fn apply_flow(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    input: &FlowInput,
    actor: &Actor,
) -> AppResult<()> {
    if input.steps.len() > MAX_STEPS {
        return Err(AppError::field(
            "steps",
            format!("A flow can have at most {} steps", MAX_STEPS),
        ));
    }
    // One flow edit at a time per table
    let slug: String = sqlx::query_scalar("SELECT slug FROM item_types WHERE id = $1 FOR UPDATE")
        .bind(item_type_id)
        .fetch_one(&mut *conn)
        .await?;

    let steps = validate_steps(conn, input).await?;

    sqlx::query("DELETE FROM approval_steps WHERE item_type_id = $1")
        .bind(item_type_id)
        .execute(&mut *conn)
        .await?;
    for (i, step) in steps.iter().enumerate() {
        sqlx::query(
            r#"INSERT INTO approval_steps (id, item_type_id, position, name, rule, approver_ids, group_ids)
               VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
        )
        .bind(Uuid::now_v7())
        .bind(item_type_id)
        .bind(i as i32)
        .bind(&step.name)
        .bind(&step.rule)
        .bind(&step.approver_ids)
        .bind(&step.group_ids)
        .execute(&mut *conn)
        .await?;
    }
    sqlx::query(
        "UPDATE item_types SET approval_flow_updated_at = NOW(), approval_flow_updated_by = $1 WHERE id = $2",
    )
    .bind(&actor.name)
    .bind(item_type_id)
    .execute(&mut *conn)
    .await?;
    insert_outbox(
        conn,
        "item_type",
        item_type_id,
        "APPROVAL_FLOW_UPDATED",
        serde_json::json!({ "slug": slug, "steps": steps, "updated_by": actor.name }),
    )
    .await?;
    Ok(())
}

/// Check a flow's steps (names, rules, known people and groups) and return
/// them cleaned; 422 details keyed `steps.{i}.{field}`.
pub async fn validate_steps(
    conn: &mut PgConnection,
    input: &FlowInput,
) -> AppResult<Vec<FlowStep>> {
    if input.steps.len() > MAX_STEPS {
        return Err(AppError::field(
            "steps",
            format!("A flow can have at most {} steps", MAX_STEPS),
        ));
    }
    let known: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM users")
        .fetch_all(&mut *conn)
        .await?;
    let known_groups: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM groups")
        .fetch_all(&mut *conn)
        .await?;
    let mut errors = std::collections::HashMap::new();
    let mut steps = Vec::with_capacity(input.steps.len());
    for (i, step) in input.steps.iter().enumerate() {
        let name = step.name.trim().to_string();
        if name.is_empty() || name.chars().count() > 60 {
            errors.insert(
                format!("steps.{}.name", i),
                "Give the step a name (up to 60 characters)".to_string(),
            );
        } else if steps
            .iter()
            .any(|s: &FlowStep| s.name.eq_ignore_ascii_case(&name))
        {
            errors.insert(
                format!("steps.{}.name", i),
                "Another step already has this name".to_string(),
            );
        }
        let rule = step.rule.clone().unwrap_or_else(|| RULE_ANY.to_string());
        if rule != RULE_ANY && rule != RULE_ALL {
            errors.insert(
                format!("steps.{}.rule", i),
                "Rule must be 'any' or 'all'".to_string(),
            );
        }
        let mut approver_ids = Vec::new();
        for id in &step.approver_ids {
            if !known.contains(id) {
                errors.insert(
                    format!("steps.{}.approver_ids", i),
                    format!("Unknown user {}", id),
                );
            } else if !approver_ids.contains(id) {
                approver_ids.push(*id);
            }
        }
        let mut group_ids = Vec::new();
        for id in &step.group_ids {
            if !known_groups.contains(id) {
                errors.insert(
                    format!("steps.{}.group_ids", i),
                    format!("Unknown group {}", id),
                );
            } else if !group_ids.contains(id) {
                group_ids.push(*id);
            }
        }
        let flow_step = FlowStep {
            name,
            rule,
            approver_ids,
            group_ids,
        };
        if flow_step.rule == RULE_ALL
            && (flow_step.is_open_to_approvers()
                || approvals::step_deciders(conn, &flow_step, None)
                    .await?
                    .len()
                    < 2)
        {
            errors.insert(
                format!("steps.{}.rule", i),
                "\"Everyone must approve\" needs at least two named approvers or group members"
                    .to_string(),
            );
        }
        steps.push(flow_step);
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }

    Ok(steps)
}
