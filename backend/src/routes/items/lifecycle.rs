use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::Actor;
use crate::audit::{insert_audit, insert_outbox};
use crate::error::{AppError, AppResult};
use crate::graph_engine;
use crate::models::*;

use super::hydrate::{build_search_text, fetch_hydrated, load_item_for_update};

/// Release a Draft item: pin every outbound link to its target's current
/// revision and freeze the item. Blocked (409) while any outbound link is suspect.
pub async fn release_item(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
) -> AppResult<Json<HydratedItem>> {
    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, id).await?;
    let now = chrono::Utc::now();

    if item.lifecycle_state != LIFECYCLE_DRAFT {
        return Err(AppError::Conflict(format!(
            "{} {} is already {}; only Draft items can be released",
            item.item_code, item.revision, item.lifecycle_state
        )));
    }
    if !item.is_latest {
        return Err(AppError::Conflict(
            "Only the latest revision can be released".to_string(),
        ));
    }

    let suspect_fields = graph_engine::suspect_fields(&mut tx, id).await?;
    if !suspect_fields.is_empty() {
        return Err(AppError::Conflict(format!(
            "Cannot release {} {}: suspect links must be reviewed and cleared first ({})",
            item.item_code,
            item.revision,
            suspect_fields.join(", ")
        )));
    }

    // Pin outbound links to the target revision they currently point at
    let pinned = graph_engine::pin_outbound_links(&mut tx, id).await?;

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
    .fetch_all(&mut *tx)
    .await?;
    for (old_id, old_rev) in &superseded {
        insert_audit(
            &mut tx,
            &actor,
            *old_id,
            "OBSOLETE",
            Some("lifecycle_state"),
            Some(serde_json::json!(LIFECYCLE_RELEASED)),
            Some(serde_json::json!(LIFECYCLE_OBSOLETE)),
            now,
        )
        .await?;
        insert_outbox(
            &mut tx,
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
        .execute(&mut *tx)
        .await?;

    insert_audit(
        &mut tx,
        &actor,
        id,
        "RELEASE",
        Some("lifecycle_state"),
        Some(serde_json::json!(LIFECYCLE_DRAFT)),
        Some(serde_json::json!(LIFECYCLE_RELEASED)),
        now,
    )
    .await?;

    let pinned_payload: Vec<serde_json::Value> = pinned.iter().map(|p| p.to_json()).collect();
    insert_outbox(
        &mut tx,
        "item",
        id,
        "ITEM_RELEASED",
        serde_json::json!({ "item_code": item.item_code, "revision": item.revision, "pinned_links": pinned_payload }),
    )
    .await?;

    tx.commit().await?;
    Ok(Json(fetch_hydrated(&pool, id).await?))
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
            "{} {} is {}; only Released items can be revised",
            item.item_code, item.revision, item.lifecycle_state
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
