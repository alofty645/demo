use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::Actor;
use crate::approvals;
use crate::audit::{
    insert_audit, insert_audit_commented, insert_audit_with_comment, insert_outbox,
};
use crate::error::{AppError, AppResult};
use crate::graph_engine;
use crate::models::*;

use super::hydrate::{build_search_text, fetch_hydrated, load_item_for_update};

/// Release an In Review item directly (kept for tests and scripts; the UI
/// releases through `/approve`). Pins every outbound link to its target's
/// current revision and freezes the item. Blocked (409) while any outbound link is suspect.
pub async fn release_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
) -> AppResult<Json<HydratedItem>> {
    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;
    if item.lifecycle_state != LIFECYCLE_IN_REVIEW {
        return Err(AppError::Conflict(format!(
            "{} {} is {}; only records waiting for approval can be released",
            item.item_code,
            item.revision,
            state_label(&item.lifecycle_state)
        )));
    }
    let now = chrono::Utc::now();
    release_in_tx(&mut tx, &actor, &item, "RELEASE", None, now).await?;
    // A direct release ends any approval in progress
    sqlx::query(
        "UPDATE approval_requests SET status = 'approved', closed_at = $1 WHERE item_id = $2 AND status = 'pending'",
    )
    .bind(now)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
}

/// Submit a Draft for approval. The record locks until its table's approval
/// flow finishes. Refused (409) while it has suspect links, so those are
/// cleared in Draft, and when a step has nobody but the submitter to decide it.
pub async fn submit_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
    body: Bytes,
) -> AppResult<Json<HydratedItem>> {
    let note = optional_body::<SubmitInput>(&body)?
        .note
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());

    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;
    let now = chrono::Utc::now();
    crate::windchill::ensure_writable_id(&mut tx, item.item_type_id).await?;

    if item.lifecycle_state != LIFECYCLE_DRAFT {
        return Err(AppError::Conflict(format!(
            "{} {} is {}; only Draft records can be submitted",
            item.item_code,
            item.revision,
            state_label(&item.lifecycle_state)
        )));
    }
    if !item.is_latest {
        return Err(AppError::Conflict(
            "Only the latest revision can be submitted".to_string(),
        ));
    }
    let suspect_fields = graph_engine::suspect_fields(&mut tx, id).await?;
    if !suspect_fields.is_empty() {
        return Err(AppError::Conflict(format!(
            "Cannot submit {} {}: suspect links must be reviewed and cleared first ({})",
            item.item_code,
            item.revision,
            suspect_fields.join(", ")
        )));
    }

    // The table's flow, copied into the request so later edits to the flow
    // never change an approval already in progress
    let steps = approvals::configured_flow(&mut tx, item.item_type_id)
        .await?
        .unwrap_or_else(approvals::default_flow);
    let mut first_deciders = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        let deciders = approvals::step_deciders(&mut tx, step, Some(actor.id)).await?;
        if deciders.is_empty() {
            return Err(AppError::Conflict(format!(
                "Step \"{}\" of this table's approval flow has nobody but you to approve it. \
                 Ask for the approval flow to be changed.",
                step.name
            )));
        }
        if i == 0 {
            first_deciders = deciders;
        }
    }

    sqlx::query("UPDATE items SET lifecycle_state = 'InReview', updated_at = $1 WHERE id = $2")
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let request_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO approval_requests (id, item_id, status, steps, current_step, submitted_by,
                                          submitted_by_id, submitted_at, note)
           VALUES ($1, $2, 'pending', $3, 0, $4, $5, $6, $7)"#,
    )
    .bind(request_id)
    .bind(id)
    .bind(sqlx::types::Json(&steps))
    .bind(&actor.name)
    .bind(actor.id)
    .bind(now)
    .bind(&note)
    .execute(&mut *tx)
    .await?;
    insert_audit_with_comment(
        &mut tx,
        &actor,
        id,
        "SUBMIT",
        LIFECYCLE_DRAFT,
        LIFECYCLE_IN_REVIEW,
        note.as_deref(),
        now,
    )
    .await?;
    insert_outbox(
        &mut tx,
        "item",
        id,
        "ITEM_SUBMITTED",
        serde_json::json!({
            "item_code": item.item_code, "revision": item.revision, "note": note,
            "approval_request_id": request_id, "steps": steps
        }),
    )
    .await?;

    let ids: Vec<Uuid> = first_deciders.iter().map(|p| p.id).collect();
    let step_note = if steps.len() > 1 {
        format!("Step 1 of {}: {}", steps.len(), steps[0].name)
    } else {
        format!("Submitted by {}", actor.name)
    };
    let body = match &note {
        Some(n) => format!("{}. \u{201c}{}\u{201d}", step_note, n),
        None => step_note,
    };
    approvals::notify(
        &mut tx,
        &ids,
        approvals::NOTIFY_WAITING,
        Some(id),
        &format!(
            "{} Rev {} is waiting for your approval",
            item.item_code, item.revision
        ),
        Some(&body),
        &actor,
        now,
    )
    .await?;

    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
}

/// Approve the current step of an In Review item. The last step releases it.
/// Only the step's deciders may approve, and never the person who submitted.
pub async fn approve_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
    body: Bytes,
) -> AppResult<Json<HydratedItem>> {
    let comment = optional_body::<ApproveInput>(&body)?
        .comment
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty());

    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;
    require_in_review(&item)?;
    let request = approvals::pending_request_for_update(&mut tx, id).await?;
    let step = request.step().clone();
    let deciders = approvals::step_deciders(&mut tx, &step, request.submitted_by_id).await?;
    let approved = approvals::step_approvals(&mut tx, request.id, request.current_step).await?;
    if let Some(reason) = approvals::decide_blocker(&actor, &request, &deciders, &approved) {
        return Err(AppError::Forbidden(reason));
    }

    let now = chrono::Utc::now();
    approvals::insert_decision(
        &mut tx,
        &request,
        &actor,
        "approve",
        comment.as_deref(),
        now,
    )
    .await?;
    let mut approved = approved;
    approved.push(actor.id);
    let step_done = approvals::step_complete(&step, &deciders, &approved);
    let only_actor = if step_done { None } else { Some(actor.id) };
    approvals::clear_waiting(&mut tx, id, only_actor, now).await?;
    let code = format!("{} Rev {}", item.item_code, item.revision);
    let submitter: Vec<Uuid> = request.submitted_by_id.into_iter().collect();

    if step_done && request.is_last_step() {
        // A suspect that appeared while in review returns 409 and rolls back:
        // the record stays In Review for the approver to reject.
        release_in_tx(&mut tx, &actor, &item, "APPROVE", comment.as_deref(), now).await?;
        sqlx::query(
            "UPDATE approval_requests SET status = 'approved', closed_at = $1 WHERE id = $2",
        )
        .bind(now)
        .bind(request.id)
        .execute(&mut *tx)
        .await?;
        let body = match &comment {
            Some(c) => format!("Approved by {}. \u{201c}{}\u{201d}", actor.name, c),
            None => format!("Approved by {}", actor.name),
        };
        approvals::notify(
            &mut tx,
            &submitter,
            approvals::NOTIFY_APPROVED,
            Some(id),
            &format!("{} was approved and released", code),
            Some(&body),
            &actor,
            now,
        )
        .await?;
    } else if step_done {
        // On to the next step
        let next_index = request.current_step + 1;
        let next = request.steps[next_index as usize].clone();
        sqlx::query("UPDATE approval_requests SET current_step = $1 WHERE id = $2")
            .bind(next_index)
            .bind(request.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE items SET updated_at = $1 WHERE id = $2")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        insert_audit_commented(
            &mut tx,
            &actor,
            id,
            "APPROVE_STEP",
            Some("approval_step"),
            Some(serde_json::json!(step.name)),
            Some(serde_json::json!(next.name)),
            comment.as_deref(),
            now,
        )
        .await?;
        insert_outbox(
            &mut tx,
            "item",
            id,
            "APPROVAL_STEP_APPROVED",
            serde_json::json!({ "item_code": item.item_code, "revision": item.revision,
                                "approval_request_id": request.id, "step": step.name, "next_step": next.name }),
        )
        .await?;
        let next_deciders =
            approvals::step_deciders(&mut tx, &next, request.submitted_by_id).await?;
        let next_ids: Vec<Uuid> = next_deciders.iter().map(|p| p.id).collect();
        let step_text = format!(
            "Step {} of {}: {}. {} approved \u{201c}{}\u{201d}",
            next_index + 1,
            request.steps.len(),
            next.name,
            actor.name,
            step.name
        );
        approvals::notify(
            &mut tx,
            &next_ids,
            approvals::NOTIFY_WAITING,
            Some(id),
            &format!("{} is waiting for your approval", code),
            Some(&step_text),
            &actor,
            now,
        )
        .await?;
        let names: Vec<&str> = next_deciders.iter().map(|p| p.name.as_str()).collect();
        let word = if next.rule == approvals::RULE_ALL {
            "and"
        } else {
            "or"
        };
        approvals::notify(
            &mut tx,
            &submitter,
            approvals::NOTIFY_PROGRESS,
            Some(id),
            &format!(
                "{} approved \u{201c}{}\u{201d} for {}",
                actor.name, step.name, code
            ),
            Some(&format!(
                "Next: {}, for {}",
                next.name,
                approvals::join_names_with(&names, word)
            )),
            &actor,
            now,
        )
        .await?;
    } else {
        // An all-of step with approvers still to go
        let waiting = approvals::still_waiting_on(&step, &deciders, &approved);
        let names: Vec<&str> = waiting.iter().map(|p| p.name.as_str()).collect();
        sqlx::query("UPDATE items SET updated_at = $1 WHERE id = $2")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        insert_audit_commented(
            &mut tx,
            &actor,
            id,
            "APPROVE_STEP",
            Some("approval_step"),
            Some(serde_json::json!(step.name)),
            Some(serde_json::json!(step.name)),
            comment.as_deref(),
            now,
        )
        .await?;
        approvals::notify(
            &mut tx,
            &submitter,
            approvals::NOTIFY_PROGRESS,
            Some(id),
            &format!(
                "{} approved \u{201c}{}\u{201d} for {}",
                actor.name, step.name, code
            ),
            Some(&format!(
                "Still waiting on {}",
                approvals::join_names_with(&names, "and")
            )),
            &actor,
            now,
        )
        .await?;
    }

    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
}

/// Reject an In Review item back to Draft with a required comment. Any
/// decider of the current step can reject; the whole request ends.
pub async fn reject_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
    body: Bytes,
) -> AppResult<Json<HydratedItem>> {
    let comment = optional_body::<RejectInput>(&body)?
        .comment
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty());

    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;
    require_in_review(&item)?;
    let request = approvals::pending_request_for_update(&mut tx, id).await?;
    let step = request.step().clone();
    let deciders = approvals::step_deciders(&mut tx, &step, request.submitted_by_id).await?;
    let approved = approvals::step_approvals(&mut tx, request.id, request.current_step).await?;
    if let Some(reason) = approvals::decide_blocker(&actor, &request, &deciders, &approved) {
        return Err(AppError::Forbidden(reason));
    }
    let comment = comment.ok_or_else(|| {
        AppError::field(
            "comment",
            "Say why it is rejected so the engineer knows what to fix",
        )
    })?;
    let now = chrono::Utc::now();

    approvals::insert_decision(&mut tx, &request, &actor, "reject", Some(&comment), now).await?;
    approvals::clear_waiting(&mut tx, id, None, now).await?;
    sqlx::query("UPDATE approval_requests SET status = 'rejected', closed_at = $1 WHERE id = $2")
        .bind(now)
        .bind(request.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE items SET lifecycle_state = 'Draft', updated_at = $1 WHERE id = $2")
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    insert_audit_with_comment(
        &mut tx,
        &actor,
        id,
        "REJECT",
        LIFECYCLE_IN_REVIEW,
        LIFECYCLE_DRAFT,
        Some(&comment),
        now,
    )
    .await?;
    insert_outbox(
        &mut tx,
        "item",
        id,
        "ITEM_REJECTED",
        serde_json::json!({ "item_code": item.item_code, "revision": item.revision, "comment": comment,
                            "approval_request_id": request.id, "step": step.name }),
    )
    .await?;
    let submitter: Vec<Uuid> = request.submitted_by_id.into_iter().collect();
    approvals::notify(
        &mut tx,
        &submitter,
        approvals::NOTIFY_REJECTED,
        Some(id),
        &format!(
            "{} Rev {} was rejected back to Draft",
            item.item_code, item.revision
        ),
        Some(&if request.steps.len() > 1 {
            format!(
                "{} at \u{201c}{}\u{201d}: \u{201c}{}\u{201d}",
                actor.name, step.name, comment
            )
        } else {
            format!("{}: \u{201c}{}\u{201d}", actor.name, comment)
        }),
        &actor,
        now,
    )
    .await?;

    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
}

/// Everything waiting for approval, oldest submission first, with where each
/// one is in its flow and whether the acting user can decide it now.
pub async fn list_approvals(
    State(pool): State<PgPool>,
    actor: Actor,
) -> AppResult<Json<Vec<PendingApproval>>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        type_slug: String,
        type_name: String,
        #[sqlx(flatten)]
        request: approvals::ApprovalRequest,
    }
    let rows = sqlx::query_as::<_, Row>(
        r#"SELECT t.slug AS type_slug, t.name AS type_name,
                  r.id, r.item_id, r.status, r.steps, r.current_step, r.submitted_by,
                  r.submitted_by_id, r.submitted_at, r.note, r.closed_at
           FROM approval_requests r
           JOIN items i ON i.id = r.item_id
           JOIN item_types t ON t.id = i.item_type_id
           WHERE r.status = 'pending' AND i.lifecycle_state = 'InReview'
           ORDER BY r.submitted_at, r.id"#,
    )
    .fetch_all(&pool)
    .await?;

    let mut conn = pool.acquire().await?;
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        let request = row.request;
        let step = request.step().clone();
        let deciders = approvals::step_deciders(&mut conn, &step, request.submitted_by_id).await?;
        let approved =
            approvals::step_approvals(&mut conn, request.id, request.current_step).await?;
        let can_decide =
            approvals::decide_blocker(&actor, &request, &deciders, &approved).is_none();
        result.push(PendingApproval {
            item: fetch_hydrated(&pool, request.item_id).await?,
            type_slug: row.type_slug,
            type_name: row.type_name,
            submitted_by: request.submitted_by.clone(),
            submitted_by_id: request.submitted_by_id,
            submitted_at: request.submitted_at,
            note: request.note.clone(),
            step_number: request.current_step + 1,
            step_count: request.steps.len() as i32,
            step_name: step.name.clone(),
            waiting_on: approvals::still_waiting_on(&step, &deciders, &approved)
                .into_iter()
                .map(|p| p.name)
                .collect(),
            can_decide,
        });
    }
    Ok(Json(result))
}

/// The submit/reject bodies are optional: an empty body (with or without a
/// JSON content type) means "no note"; malformed JSON is a 400 in our format.
fn optional_body<T: serde::de::DeserializeOwned + Default>(body: &Bytes) -> AppResult<T> {
    if body.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(T::default());
    }
    serde_json::from_slice::<Option<T>>(body)
        .map(Option::unwrap_or_default)
        .map_err(|e| AppError::BadRequest(format!("Request body is not valid JSON: {}", e)))
}

/// The second of two racing decisions finds the row already decided.
fn require_in_review(item: &Item) -> AppResult<()> {
    if item.lifecycle_state != LIFECYCLE_IN_REVIEW {
        return Err(AppError::Conflict(format!(
            "No longer in review: {} {} is {}",
            item.item_code,
            item.revision,
            state_label(&item.lifecycle_state)
        )));
    }
    Ok(())
}

fn state_label(state: &str) -> &str {
    if state == LIFECYCLE_IN_REVIEW {
        "In Review"
    } else {
        state
    }
}

/// Shared by release and approve. The caller has locked the row and checked
/// it is In Review; this checks suspects, pins links, obsoletes the previous
/// Released revision and writes the audit/outbox rows.
async fn release_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: &Actor,
    item: &Item,
    action: &str,
    comment: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
) -> AppResult<()> {
    let id = item.id;
    if !item.is_latest {
        return Err(AppError::Conflict(
            "Only the latest revision can be released".to_string(),
        ));
    }

    let suspect_fields = graph_engine::suspect_fields(tx, id).await?;
    if !suspect_fields.is_empty() {
        return Err(AppError::Conflict(format!(
            "Cannot release {} {}: suspect links must be reviewed and cleared first ({})",
            item.item_code,
            item.revision,
            suspect_fields.join(", ")
        )));
    }

    // Pin outbound links to the target revision they currently point at
    let pinned = graph_engine::pin_outbound_links(tx, id).await?;

    // Any previously released revision of this item is superseded
    let superseded: Vec<(Uuid, String)> = sqlx::query_as(
        r#"UPDATE items SET lifecycle_state = 'Obsolete', updated_at = $1
           WHERE item_type_id = $2 AND item_code = $3 AND id <> $4 AND lifecycle_state = 'Released'
           RETURNING id, revision"#,
    )
    .bind(now)
    .bind(item.item_type_id)
    .bind(&item.item_code)
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    for (old_id, old_rev) in &superseded {
        insert_audit(
            tx,
            actor,
            *old_id,
            "OBSOLETE",
            Some("lifecycle_state"),
            Some(serde_json::json!(LIFECYCLE_RELEASED)),
            Some(serde_json::json!(LIFECYCLE_OBSOLETE)),
            now,
        )
        .await?;
        insert_outbox(
            tx,
            "item",
            *old_id,
            "ITEM_OBSOLETED",
            serde_json::json!({ "item_code": item.item_code, "revision": old_rev, "superseded_by": item.revision }),
        )
        .await?;
    }

    sqlx::query("UPDATE items SET lifecycle_state = 'Released', updated_at = $1 WHERE id = $2")
        .bind(now)
        .bind(id)
        .execute(&mut **tx)
        .await?;

    insert_audit_with_comment(
        tx,
        actor,
        id,
        action,
        LIFECYCLE_IN_REVIEW,
        LIFECYCLE_RELEASED,
        comment,
        now,
    )
    .await?;

    let pinned_payload: Vec<serde_json::Value> = pinned.iter().map(|p| p.to_json()).collect();
    insert_outbox(
        tx,
        "item",
        id,
        "ITEM_RELEASED",
        serde_json::json!({ "item_code": item.item_code, "revision": item.revision, "pinned_links": pinned_payload, "via": action }),
    )
    .await?;
    Ok(())
}

/// Create the next Draft revision of a Released item. Unpinned inbound links
/// follow the new revision and become suspect; pinned links stay on the old one.
pub async fn revise_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
) -> AppResult<Json<HydratedItem>> {
    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;
    let now = chrono::Utc::now();
    crate::windchill::ensure_writable_id(&mut tx, item.item_type_id).await?;

    if !item.is_latest {
        return Err(AppError::Conflict(format!(
            "{} {} is not the latest revision; revise the latest one instead",
            item.item_code, item.revision
        )));
    }
    if item.lifecycle_state != LIFECYCLE_RELEASED {
        return Err(AppError::Conflict(format!(
            "{} {} is {}; only Released records can be revised",
            item.item_code,
            item.revision,
            state_label(&item.lifecycle_state)
        )));
    }

    let new_rev = next_revision(&item.revision);
    let new_id = Uuid::now_v7();
    let search_text = build_search_text(&item.item_code, &new_rev, &item.properties);

    sqlx::query("UPDATE items SET is_latest = false, updated_at = $1 WHERE id = $2")
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest, lifecycle_state,
                              classification, external_id, external_url,
                              properties, search_text, created_by, created_by_id,
                              created_at, updated_at, owner_user_id, owner_group_id)
           VALUES ($1, $2, $3, $4, true, 'Draft', $5, $6, $7, $8, $9, $10, $11, $12, $12, $13, $14)"#,
    )
    .bind(new_id)
    .bind(item.item_type_id)
    .bind(&item.item_code)
    .bind(&new_rev)
    .bind(&item.classification)
    .bind(&item.external_id)
    .bind(&item.external_url)
    .bind(&item.properties)
    .bind(&search_text)
    .bind(&actor.name)
    .bind(actor.id)
    .bind(now)
    // The record's own owner carries over to the new revision
    .bind(item.owner_user_id)
    .bind(item.owner_group_id)
    .execute(&mut *tx)
    .await?;

    insert_audit(
        &mut tx,
        &actor,
        new_id,
        "REVISE",
        Some("revision"),
        Some(serde_json::json!(item.revision)),
        Some(serde_json::json!(new_rev)),
        now,
    )
    .await?;

    // Copy outbound links onto the new Draft, unpinned and pointing at each
    // target's latest revision (suspect if the target moved past the pin).
    graph_engine::copy_links_to_revision(&mut tx, &actor, id, new_id, now).await?;

    // The new Draft starts with the same files (shared bytes, own rows)
    crate::attachments::copy_to_revision(&mut tx, id, new_id).await?;

    // Unpinned inbound links follow the new revision and become suspect
    let suspect_sources =
        graph_engine::propagate_suspects(&mut tx, &actor, id, new_id, now).await?;
    let suspect_link_count = suspect_sources.len();

    // Tell the owner of each record that now has a suspect link
    let sources: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT id, item_code, revision FROM items WHERE id = ANY($1) ORDER BY item_code",
    )
    .bind(&suspect_sources)
    .fetch_all(&mut *tx)
    .await?;
    let recipients = crate::owners::owner_recipients(&mut tx, &suspect_sources).await?;
    for (source_id, source_code, source_rev) in sources {
        let Some(people) = recipients.get(&source_id) else {
            continue;
        };
        approvals::notify(
            &mut tx,
            people,
            approvals::NOTIFY_SUSPECT,
            Some(source_id),
            &format!("{} Rev {} has a suspect link", source_code, source_rev),
            Some(&format!(
                "{} revised {} to Rev {}. Check it still fits, then clear the suspect flag.",
                actor.name, item.item_code, new_rev
            )),
            &actor,
            now,
        )
        .await?;
    }

    insert_outbox(
        &mut tx,
        "item",
        new_id,
        "ITEM_REVISED",
        serde_json::json!({
            "item_code": item.item_code,
            "previous_item_id": id,
            "old_revision": item.revision,
            "new_revision": new_rev,
            "suspect_link_count": suspect_link_count
        }),
    )
    .await?;

    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, new_id).await?))
}

pub async fn clear_suspect(
    State(pool): State<PgPool>,
    Path(link_id): Path<Uuid>,
    actor: Actor,
) -> AppResult<StatusCode> {
    let mut tx = pool.begin().await?;
    graph_engine::clear_suspect(&mut tx, &actor, link_id, chrono::Utc::now()).await?;
    tx.commit().await?;

    Ok(StatusCode::NO_CONTENT)
}

/// Next revision letter: A -> B, Z -> AA, AZ -> BA. Legacy "1.A" input is accepted.
pub(crate) fn next_revision(current: &str) -> String {
    let letters = current.rsplit('.').next().unwrap_or("");
    if letters.is_empty() || !letters.chars().all(|c| c.is_ascii_uppercase()) {
        return "A".to_string();
    }

    let mut chars: Vec<u8> = letters.bytes().collect();
    let mut i = chars.len();
    loop {
        if i == 0 {
            chars.insert(0, b'A');
            break;
        }
        i -= 1;
        if chars[i] == b'Z' {
            chars[i] = b'A';
        } else {
            chars[i] += 1;
            break;
        }
    }
    String::from_utf8(chars).unwrap()
}

#[cfg(test)]
mod tests {
    use super::next_revision;

    #[test]
    fn revision_letters_increment() {
        assert_eq!(next_revision("A"), "B");
        assert_eq!(next_revision("Z"), "AA");
        assert_eq!(next_revision("AZ"), "BA");
        assert_eq!(next_revision("ZZ"), "AAA");
        assert_eq!(next_revision("1.C"), "D");
    }
}
