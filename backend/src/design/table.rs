//! Table design drafts: changes to a table's columns, column rules,
//! formatting rules, owner and approval flow.
//!
//! A table draft keeps the edits its author made, in order, as operations in
//! `content.ops`. Each edit is checked by applying every operation so far to
//! the live table inside a savepoint (with the same functions that change
//! live tables), then rolled back; so a draft is always valid against the
//! table as it is now. Reading a draft, listing its changes and publishing it
//! all replay the operations the same way: a read or the change list rolls
//! back, publish keeps them.
//!
//! New columns keep the id the draft first gave them, so later edits in the
//! draft (rules, delete) can name them.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::review::{
    describe_flow, describe_owner, Change, ACTION_ADD, ACTION_CHANGE, ACTION_REMOVE,
};
use super::{read_scope, write_scope, DesignPolicy, Draft, DraftQuery, Target};
use crate::actor::{Actor, Role};
use crate::approvals::{self, FlowStep};
use crate::data_quality;
use crate::error::{AppError, AppResult};
use crate::models::{
    CreateFieldDefinition, FieldDefinition, FieldWithViolations, UpdateFieldDefinition,
};
use crate::owners::OwnerRef;
use crate::routes::approval_flows::FlowInput;
use crate::routes::format_rules::{FormatRules, FormatRulesInput};
use crate::routes::items::hydrate::get_fields_for_type;

/// One edit to a table's design.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TableOp {
    AddField {
        id: Uuid,
        input: CreateFieldDefinition,
    },
    /// Several columns added together (a Windchill column and its lookups)
    AddFields {
        ids: Vec<Uuid>,
        inputs: Vec<CreateFieldDefinition>,
    },
    UpdateField {
        field_id: Uuid,
        input: UpdateFieldDefinition,
    },
    DeleteField {
        field_id: Uuid,
    },
    FormatRules {
        input: FormatRulesInput,
    },
    Owner {
        owner: Option<OwnerRef>,
    },
    Flow {
        input: FlowInput,
    },
}

/// A table's design at one moment (live, or with a draft applied).
#[derive(Debug, Clone)]
pub struct TableSnapshot {
    pub fields: Vec<FieldDefinition>,
    pub format_rules: FormatRules,
    pub owner: Option<OwnerRef>,
    /// The configured flow; empty = the default (one step, any Approver)
    pub flow: Vec<FlowStep>,
}

/// What a design write returns: the columns it touched (with how many
/// records break their rules) and the table's design after it.
#[derive(Debug)]
pub struct Written {
    pub fields: Vec<FieldWithViolations>,
    pub state: TableSnapshot,
}

pub async fn snapshot(conn: &mut PgConnection, item_type_id: Uuid) -> AppResult<TableSnapshot> {
    let fields = get_fields_for_type(&mut *conn, item_type_id).await?;
    let format_rules = crate::routes::format_rules::read_format_rules(conn, item_type_id).await?;
    let (user, group): (Option<Uuid>, Option<Uuid>) =
        sqlx::query_as("SELECT owner_user_id, owner_group_id FROM item_types WHERE id = $1")
            .bind(item_type_id)
            .fetch_one(&mut *conn)
            .await?;
    let flow = approvals::configured_flow(conn, item_type_id)
        .await?
        .unwrap_or_default();
    Ok(TableSnapshot {
        fields,
        format_rules,
        owner: OwnerRef::from_columns(user, group),
        flow,
    })
}

/// Apply one edit to the table (in the caller's transaction).
pub async fn apply(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    op: &TableOp,
    by: &Actor,
) -> AppResult<Vec<FieldDefinition>> {
    use crate::routes::item_types::{add_field_tx, delete_field_tx, update_field_tx};
    Ok(match op {
        TableOp::AddField { id, input } => {
            vec![add_field_tx(conn, item_type_id, input.clone(), *id).await?]
        }
        TableOp::AddFields { ids, inputs } => {
            let mut out = Vec::with_capacity(inputs.len());
            for (id, input) in ids.iter().zip(inputs) {
                out.push(add_field_tx(conn, item_type_id, input.clone(), *id).await?);
            }
            out
        }
        TableOp::UpdateField { field_id, input } => {
            vec![update_field_tx(conn, item_type_id, *field_id, input.clone()).await?]
        }
        TableOp::DeleteField { field_id } => {
            vec![delete_field_tx(conn, item_type_id, *field_id).await?]
        }
        TableOp::FormatRules { input } => {
            crate::routes::format_rules::apply_format_rules(conn, item_type_id, input, by).await?;
            vec![]
        }
        TableOp::Owner { owner } => {
            crate::routes::owners::apply_table_owner(conn, item_type_id, *owner, by).await?;
            vec![]
        }
        TableOp::Flow { input } => {
            crate::routes::approval_flows::apply_flow(conn, item_type_id, input, by).await?;
            vec![]
        }
    })
}

fn ops(draft: &Draft) -> AppResult<Vec<TableOp>> {
    serde_json::from_value(draft.content.get("ops").cloned().unwrap_or(json!([])))
        .map_err(|e| AppError::Internal(anyhow::anyhow!("bad table draft content: {e}")))
}

/// The draft's author, as the person the replayed edits are made by.
fn author(draft: &Draft) -> Actor {
    Actor {
        id: draft.created_by_id.unwrap_or_default(),
        name: draft.created_by.clone(),
        title: String::new(),
        role: Role::Engineer,
    }
}

/// Apply every edit of a table draft, in order (in the caller's transaction).
pub async fn replay(conn: &mut PgConnection, draft: &Draft) -> AppResult<()> {
    let item_type_id = draft
        .item_type_id
        .ok_or_else(|| AppError::Internal(anyhow::anyhow!("table draft without a table")))?;
    let by = author(draft);
    for op in ops(draft)? {
        apply(conn, item_type_id, &op, &by).await?;
    }
    Ok(())
}

/// For reads with `?draft=`: apply that table draft in the caller's
/// transaction (which the caller rolls back). No draft = nothing to do.
pub async fn apply_read_draft(
    conn: &mut PgConnection,
    query: &DraftQuery,
    item_type_id: Uuid,
) -> AppResult<Option<Draft>> {
    let (_, draft) = read_scope(conn, query, Target::Table(item_type_id)).await?;
    if let Some(draft) = &draft {
        replay(conn, draft).await?;
    }
    Ok(draft)
}

async fn finish(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    fields: Vec<FieldDefinition>,
) -> AppResult<Written> {
    let mut out = Vec::with_capacity(fields.len());
    for field in fields {
        let violations =
            data_quality::count_field_violations_conn(conn, item_type_id, &field.key).await?;
        out.push(FieldWithViolations { field, violations });
    }
    Ok(Written {
        fields: out,
        state: snapshot(conn, item_type_id).await?,
    })
}

/// Make a design edit: live when design approvals are off and no draft is
/// named, else into the actor's draft named by `?draft=` (checked against the
/// table with the draft's earlier edits applied, then kept). 409
/// `DRAFT_REQUIRED` for a live edit while approvals are on.
pub async fn write(
    pool: &PgPool,
    policy: DesignPolicy,
    query: &DraftQuery,
    item_type_id: Uuid,
    actor: &Actor,
    op: TableOp,
) -> AppResult<Written> {
    let mut tx = pool.begin().await?;
    let (_, draft) =
        write_scope(&mut tx, policy, query, Target::Table(item_type_id), actor).await?;
    let Some(draft) = draft else {
        let fields = apply(&mut tx, item_type_id, &op, actor).await?;
        let written = finish(&mut tx, item_type_id, fields).await?;
        tx.commit().await?;
        return Ok(written);
    };
    let written = {
        let mut sp = sqlx::Connection::begin(&mut *tx).await?;
        replay(&mut sp, &draft).await?;
        let fields = apply(&mut sp, item_type_id, &op, actor).await?;
        let written = finish(&mut sp, item_type_id, fields).await?;
        sp.rollback().await?;
        written
    };
    sqlx::query(
        "UPDATE design_drafts SET content = jsonb_set(content, '{ops}', \
         COALESCE(content->'ops', '[]'::jsonb) || $2), updated_at = now() WHERE id = $1",
    )
    .bind(draft.id)
    .bind(json!([op]))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(written)
}

/// A refusal a person can act on (shown in the change list), as opposed to a
/// server fault.
fn problem_message(e: &AppError) -> Option<String> {
    match e {
        AppError::NotFound(m)
        | AppError::Conflict(m)
        | AppError::Locked(m)
        | AppError::Forbidden(m)
        | AppError::BadRequest(m) => Some(m.clone()),
        AppError::CodedConflict { message, .. } => Some(message.clone()),
        AppError::Validation(map) => {
            let mut msgs: Vec<&String> = map.values().collect();
            msgs.sort();
            Some(msgs.into_iter().cloned().collect::<Vec<_>>().join("; "))
        }
        _ => None,
    }
}

/// The table draft's changes against live; an edit that no longer applies
/// (live moved on) fails.
pub async fn changes_strict(conn: &mut PgConnection, draft: &Draft) -> AppResult<Vec<Change>> {
    let item_type_id = draft.item_type_id.unwrap_or_default();
    let before = snapshot(conn, item_type_id).await?;
    let mut sp = sqlx::Connection::begin(&mut *conn).await?;
    let after = match replay(&mut sp, draft).await {
        Ok(()) => snapshot(&mut sp, item_type_id).await,
        Err(e) => Err(e),
    };
    sp.rollback().await?;
    diff(conn, &before, &after?).await
}

/// [`changes_strict`], with an edit that no longer applies listed as a
/// `problem` change (so the draft can still be viewed, rejected or discarded).
pub async fn changes(conn: &mut PgConnection, draft: &Draft) -> AppResult<Vec<Change>> {
    // A closed draft's edits are already live (or thrown away): what it
    // changed is in the design audit
    if !draft.is_open() {
        return published_changes(conn, draft).await;
    }
    match changes_strict(conn, draft).await {
        Ok(list) => Ok(list),
        Err(e) => match problem_message(&e) {
            Some(message) => Ok(vec![Change {
                element: "problem".into(),
                key: None,
                name: format!("This draft no longer applies: {}", message),
                action: ACTION_CHANGE,
                before: None,
                after: None,
            }]),
            None => Err(e),
        },
    }
}

type AuditChangeRow = (
    String,
    Option<String>,
    String,
    String,
    Option<Value>,
    Option<Value>,
);

/// The changes a published draft made, from the design audit.
async fn published_changes(conn: &mut PgConnection, draft: &Draft) -> AppResult<Vec<Change>> {
    let rows: Vec<AuditChangeRow> = sqlx::query_as(
        "SELECT element, element_key, element_name, action, before, after FROM design_audit \
             WHERE draft_id = $1 ORDER BY id",
    )
    .bind(draft.id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(element, key, name, action, before, after)| Change {
            element,
            key,
            name,
            action: match action.as_str() {
                "add" => ACTION_ADD,
                "remove" => ACTION_REMOVE,
                _ => ACTION_CHANGE,
            },
            before,
            after,
        })
        .collect())
}

const TYPE_LABELS: [(&str, &str); 9] = [
    ("text", "Text"),
    ("number", "Number"),
    ("boolean", "Yes/no"),
    ("enum", "Choice"),
    ("unit_number", "Number with unit"),
    ("record_link", "Link"),
    ("lookup", "Lookup"),
    ("date", "Date"),
    ("formula", "Calculated"),
];

/// A column as the review screen shows it: its settings plus one line in
/// words ("Number · required · min 0").
async fn field_view(conn: &mut PgConnection, f: &FieldDefinition) -> AppResult<Value> {
    let c = &f.config;
    let mut parts = vec![TYPE_LABELS
        .iter()
        .find(|(k, _)| *k == f.data_type)
        .map(|(_, l)| l.to_string())
        .unwrap_or_else(|| f.data_type.clone())];
    if f.is_required {
        parts.push("required".into());
    }
    if let Some(target) = c
        .get("target_item_type_id")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<Uuid>().ok())
    {
        let name: Option<String> = sqlx::query_scalar("SELECT name FROM item_types WHERE id = $1")
            .bind(target)
            .fetch_optional(&mut *conn)
            .await?;
        parts.push(format!(
            "to {}",
            name.unwrap_or_else(|| "another table".into())
        ));
    }
    if c.get("allow_multiple").and_then(|v| v.as_bool()) == Some(true) {
        parts.push("several records".into());
    }
    if c.get("unique").and_then(|v| v.as_bool()) == Some(true) {
        parts.push("unique".into());
    }
    if let Some(v) = c.get("min").filter(|v| !v.is_null()) {
        parts.push(format!("min {}", v));
    }
    if let Some(v) = c.get("max").filter(|v| !v.is_null()) {
        parts.push(format!("max {}", v));
    }
    if let Some(v) = c.get("unit").and_then(|v| v.as_str()) {
        parts.push(format!("unit {}", v));
    }
    if let Some(opts) = c.get("options").and_then(|v| v.as_array()) {
        let names: Vec<String> = opts
            .iter()
            .filter_map(|o| {
                o.as_str()
                    .map(str::to_string)
                    .or_else(|| o.get("label").and_then(|l| l.as_str()).map(str::to_string))
            })
            .collect();
        if !names.is_empty() {
            parts.push(format!("options {}", names.join(", ")));
        }
    }
    if let Some(v) = c.get("pattern").and_then(|v| v.as_str()) {
        let hint = c.get("pattern_hint").and_then(|v| v.as_str()).unwrap_or(v);
        parts.push(format!("format {}", hint));
    }
    if let Some(v) = c.get("expression").and_then(|v| v.as_str()) {
        parts.push(format!("= {}", v));
    }
    if let Some(v) = c.get("aggregate").and_then(|v| v.as_str()) {
        parts.push(v.to_string());
    }
    Ok(json!({
        "name": f.name,
        "key": f.key,
        "data_type": f.data_type,
        "config": f.config,
        "is_required": f.is_required,
        "summary": parts.join(" · "),
    }))
}

fn flow_json(flow: &[FlowStep]) -> Value {
    if flow.is_empty() {
        Value::Null
    } else {
        json!(flow)
    }
}

async fn diff(
    conn: &mut PgConnection,
    before: &TableSnapshot,
    after: &TableSnapshot,
) -> AppResult<Vec<Change>> {
    let mut out = Vec::new();
    let old: HashMap<Uuid, &FieldDefinition> = before.fields.iter().map(|f| (f.id, f)).collect();
    let new_ids: std::collections::HashSet<Uuid> = after.fields.iter().map(|f| f.id).collect();
    for f in &after.fields {
        match old.get(&f.id) {
            None => out.push(Change {
                element: "field".into(),
                key: Some(f.key.clone()),
                name: f.name.clone(),
                action: ACTION_ADD,
                before: None,
                after: Some(field_view(conn, f).await?),
            }),
            Some(o)
                if o.config != f.config || o.is_required != f.is_required || o.name != f.name =>
            {
                out.push(Change {
                    element: "field".into(),
                    key: Some(f.key.clone()),
                    name: f.name.clone(),
                    action: ACTION_CHANGE,
                    before: Some(field_view(conn, o).await?),
                    after: Some(field_view(conn, f).await?),
                })
            }
            Some(_) => {}
        }
    }
    for f in &before.fields {
        if !new_ids.contains(&f.id) {
            out.push(Change {
                element: "field".into(),
                key: Some(f.key.clone()),
                name: f.name.clone(),
                action: ACTION_REMOVE,
                before: Some(field_view(conn, f).await?),
                after: None,
            });
        }
    }
    if before.format_rules.rules != after.format_rules.rules {
        out.push(Change {
            element: "format_rules".into(),
            key: None,
            name: "Formatting rules".into(),
            action: ACTION_CHANGE,
            before: Some(json!(before.format_rules.rules)),
            after: Some(json!(after.format_rules.rules)),
        });
    }
    if before.owner != after.owner {
        out.push(Change {
            element: "owner".into(),
            key: None,
            name: "Owner".into(),
            action: ACTION_CHANGE,
            before: Some(describe_owner(conn, &json!(before.owner)).await?),
            after: Some(describe_owner(conn, &json!(after.owner)).await?),
        });
    }
    if before.flow != after.flow {
        out.push(Change {
            element: "flow".into(),
            key: None,
            name: "Approval flow".into(),
            action: ACTION_CHANGE,
            before: Some(describe_flow(conn, &flow_json(&before.flow)).await?),
            after: Some(describe_flow(conn, &flow_json(&after.flow)).await?),
        });
    }
    Ok(out)
}
