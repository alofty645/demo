use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::{Actor, Role};
use crate::audit::{insert_audit, insert_audit_with_comment, insert_outbox};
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
    release_in_tx(&mut tx, &actor, &item, "RELEASE", chrono::Utc::now()).await?;
    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
}

/// Submit a Draft for approval. The record locks until an approver decides.
/// Refused (409) while it has suspect links, so those are cleared in Draft.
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

    sqlx::query("UPDATE items SET lifecycle_state = 'InReview', updated_at = $1 WHERE id = $2")
        .bind(now)
        .bind(id)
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
        serde_json::json!({ "item_code": item.item_code, "revision": item.revision, "note": note }),
    )
    .await?;

    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
}

/// Approve an In Review item: runs the release logic. Only approvers, and
/// never the person who submitted it.
pub async fn approve_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
) -> AppResult<Json<HydratedItem>> {
    require_approver(&actor)?;

    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;
    require_in_review(&item)?;

    let submitter: Option<Uuid> = sqlx::query_scalar(
        r#"SELECT changed_by_id FROM audit_logs
           WHERE item_id = $1 AND action = 'SUBMIT'
           ORDER BY changed_at DESC, id DESC LIMIT 1"#,
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .flatten();
    if submitter == Some(actor.id) {
        return Err(AppError::Forbidden(
            "You can't approve your own submission.".to_string(),
        ));
    }

    // A suspect that appeared while in review returns 409 and rolls back:
    // the record stays In Review for the approver to reject.
    release_in_tx(&mut tx, &actor, &item, "APPROVE", chrono::Utc::now()).await?;
    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
}

/// Reject an In Review item back to Draft with a required comment.
pub async fn reject_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
    body: Bytes,
) -> AppResult<Json<HydratedItem>> {
    require_approver(&actor)?;
    let comment = optional_body::<RejectInput>(&body)?
        .comment
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .ok_or_else(|| {
            AppError::field(
                "comment",
                "Say why it is rejected so the engineer knows what to fix",
            )
        })?;

    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;
    require_in_review(&item)?;
    let now = chrono::Utc::now();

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
        serde_json::json!({ "item_code": item.item_code, "revision": item.revision, "comment": comment }),
    )
    .await?;

    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
}

/// Everything waiting for approval, oldest submission first.
pub async fn list_approvals(State(pool): State<PgPool>) -> AppResult<Json<Vec<PendingApproval>>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        type_slug: String,
        type_name: String,
        submitted_by: Option<String>,
        submitted_by_id: Option<Uuid>,
        submitted_at: Option<chrono::DateTime<chrono::Utc>>,
        note: Option<String>,
        updated_at: chrono::DateTime<chrono::Utc>,
    }
    let rows = sqlx::query_as::<_, Row>(
        r#"SELECT i.id, t.slug AS type_slug, t.name AS type_name,
                  s.changed_by AS submitted_by, s.changed_by_id AS submitted_by_id,
                  s.changed_at AS submitted_at, s.comment AS note, i.updated_at
           FROM items i
           JOIN item_types t ON t.id = i.item_type_id
           LEFT JOIN LATERAL (
               SELECT changed_by, changed_by_id, changed_at, comment FROM audit_logs
               WHERE item_id = i.id AND action = 'SUBMIT'
               ORDER BY changed_at DESC, id DESC LIMIT 1
           ) s ON true
           WHERE i.lifecycle_state = 'InReview'
           ORDER BY COALESCE(s.changed_at, i.updated_at), i.id"#,
    )
    .fetch_all(&pool)
    .await?;

    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        result.push(PendingApproval {
            item: fetch_hydrated(&pool, row.id).await?,
            type_slug: row.type_slug,
            type_name: row.type_name,
            submitted_by: row.submitted_by.unwrap_or_default(),
            submitted_by_id: row.submitted_by_id,
            submitted_at: row.submitted_at.unwrap_or(row.updated_at),
            note: row.note,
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

fn require_approver(actor: &Actor) -> AppResult<()> {
    if actor.role != Role::Approver {
        return Err(AppError::Forbidden(
            "Only approvers can approve.".to_string(),
        ));
    }
    Ok(())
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

    insert_audit(
        tx,
        actor,
        id,
        action,
        Some("lifecycle_state"),
        Some(serde_json::json!(LIFECYCLE_IN_REVIEW)),
        Some(serde_json::json!(LIFECYCLE_RELEASED)),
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
                              created_at, updated_at)
           VALUES ($1, $2, $3, $4, true, 'Draft', $5, $6, $7, $8, $9, $10, $11, $12, $12)"#,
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

    // Unpinned inbound links follow the new revision and become suspect
    let suspect_link_count =
        graph_engine::propagate_suspects(&mut tx, &actor, id, new_id, now).await?;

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
