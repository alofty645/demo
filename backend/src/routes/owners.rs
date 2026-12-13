//! Setting owners.
//!
//! - `PUT /api/item-types/{slug}/owner` `{ owner: { kind, id } | null }`: the
//!   table's default owner (Windchill tables included)
//! - `PUT /api/items/owner` `{ item_ids, owner: { kind, id } | null }`: the
//!   records' own owner (null = back to the table's); all from one table, any
//!   lifecycle state, never Windchill records. One `SET_OWNER` audit row per
//!   record whose owner changed. `updated_at` is left alone, so an owner change
//!   never causes an edit conflict.

use axum::{
    extract::{Path, State},
    Json,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::Actor;
use crate::audit::{insert_audit, insert_outbox};
use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::owners::{self, OwnerRef, OwnerView};

use super::items::hydrate::{fetch_hydrated, get_item_type_by_slug};

const MAX_RECORDS: usize = 2000;

#[derive(Debug, Deserialize)]
pub struct SetTableOwner {
    pub owner: Option<OwnerRef>,
}

#[derive(Debug, Serialize)]
pub struct TableOwner {
    pub slug: String,
    pub owner: Option<OwnerView>,
}

#[derive(Debug, Deserialize)]
pub struct SetRecordOwner {
    pub item_ids: Vec<Uuid>,
    pub owner: Option<OwnerRef>,
}

async fn owner_view(
    conn: &mut sqlx::PgConnection,
    owner: Option<OwnerRef>,
    source: &str,
) -> AppResult<Option<OwnerView>> {
    let Some(owner) = owner else { return Ok(None) };
    Ok(owners::owner_name(conn, owner)
        .await?
        .map(|name| OwnerView {
            kind: owners::kind_str(owner.kind).to_string(),
            id: owner.id,
            name,
            source: source.to_string(),
        }))
}

pub async fn get_table_owner(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
) -> AppResult<Json<TableOwner>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut conn = pool.acquire().await?;
    let owner = OwnerRef::from_columns(item_type.owner_user_id, item_type.owner_group_id);
    Ok(Json(TableOwner {
        owner: owner_view(&mut conn, owner, owners::SOURCE_TABLE).await?,
        slug: item_type.slug,
    }))
}

pub async fn set_table_owner(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    actor: Actor,
    Json(input): Json<SetTableOwner>,
) -> AppResult<Json<TableOwner>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut tx = pool.begin().await?;
    if let Some(owner) = input.owner {
        owners::check_exists(&mut tx, owner, "owner").await?;
    }
    let (user, group) = OwnerRef::columns(input.owner);
    sqlx::query("UPDATE item_types SET owner_user_id = $1, owner_group_id = $2 WHERE id = $3")
        .bind(user)
        .bind(group)
        .bind(item_type.id)
        .execute(&mut *tx)
        .await?;
    let before = OwnerRef::from_columns(item_type.owner_user_id, item_type.owner_group_id);
    insert_outbox(
        &mut tx,
        "item_type",
        item_type.id,
        "TABLE_OWNER_CHANGED",
        serde_json::json!({
            "slug": item_type.slug, "before": before, "after": input.owner, "changed_by": actor.name
        }),
    )
    .await?;
    let owner = owner_view(&mut tx, input.owner, owners::SOURCE_TABLE).await?;
    tx.commit().await?;
    Ok(Json(TableOwner {
        slug: item_type.slug,
        owner,
    }))
}

pub async fn set_record_owner(
    State(pool): State<PgPool>,
    actor: Actor,
    Json(input): Json<SetRecordOwner>,
) -> AppResult<Json<Vec<HydratedItem>>> {
    let mut ids: Vec<Uuid> = Vec::new();
    for id in &input.item_ids {
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    if ids.is_empty() {
        return Err(AppError::field("item_ids", "Pick at least one record"));
    }
    if ids.len() > MAX_RECORDS {
        return Err(AppError::field(
            "item_ids",
            format!("Set the owner of at most {} records at a time", MAX_RECORDS),
        ));
    }

    let now = Utc::now();
    let mut tx = pool.begin().await?;
    if let Some(owner) = input.owner {
        owners::check_exists(&mut tx, owner, "owner").await?;
    }
    let items = sqlx::query_as::<_, Item>(&format!(
        "SELECT {} FROM items WHERE id = ANY($1) ORDER BY item_code FOR UPDATE",
        ITEM_COLUMNS
    ))
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    if items.len() != ids.len() {
        return Err(AppError::NotFound("Record not found".to_string()));
    }
    let type_id = items[0].item_type_id;
    if items.iter().any(|i| i.item_type_id != type_id) {
        return Err(AppError::field(
            "item_ids",
            "The records must all be in the same table",
        ));
    }
    crate::windchill::ensure_writable_id(&mut tx, type_id).await?;

    let (user, group) = OwnerRef::columns(input.owner);
    let after_value = owner_audit_value(&mut tx, input.owner).await?;
    let mut changed = Vec::new();
    for item in &items {
        let before = OwnerRef::from_columns(item.owner_user_id, item.owner_group_id);
        if before == input.owner {
            continue;
        }
        sqlx::query("UPDATE items SET owner_user_id = $1, owner_group_id = $2 WHERE id = $3")
            .bind(user)
            .bind(group)
            .bind(item.id)
            .execute(&mut *tx)
            .await?;
        let before_value = owner_audit_value(&mut tx, before).await?;
        insert_audit(
            &mut tx,
            &actor,
            item.id,
            "SET_OWNER",
            Some("owner"),
            Some(before_value),
            Some(after_value.clone()),
            now,
        )
        .await?;
        changed.push(item.id);
    }
    if !changed.is_empty() {
        insert_outbox(
            &mut tx,
            "item_type",
            type_id,
            "OWNER_CHANGED",
            serde_json::json!({ "item_ids": changed, "owner": input.owner, "changed_by": actor.name }),
        )
        .await?;
    }
    tx.commit().await?;

    let mut out = Vec::with_capacity(items.len());
    for item in &items {
        out.push(fetch_hydrated(&pool, item.id).await?);
    }
    Ok(Json(out))
}

/// What the audit trail shows: the owner's name ("Pump team (group)"); null
/// means the record goes by its table's owner.
async fn owner_audit_value(
    conn: &mut sqlx::PgConnection,
    owner: Option<OwnerRef>,
) -> AppResult<serde_json::Value> {
    let Some(owner) = owner else {
        return Ok(serde_json::Value::Null);
    };
    let name = owners::owner_name(conn, owner)
        .await?
        .unwrap_or_else(|| "someone removed".to_string());
    Ok(serde_json::json!(match owner.kind {
        owners::OwnerKind::User => name,
        owners::OwnerKind::Group => format!("{} (group)", name),
    }))
}
