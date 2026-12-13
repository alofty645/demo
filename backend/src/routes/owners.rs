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
    extract::{Path, Query, State},
    Extension, Json,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::actor::Actor;
use crate::audit::{insert_audit, insert_outbox};
use crate::design::table::{self, TableOp};
use crate::design::{DesignPolicy, DraftParam};
use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::owners::{self, OwnerRef, OwnerView};

use super::items::hydrate::{fetch_hydrated_many, get_item_type_by_slug};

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

/// `GET /api/item-types/{slug}/owner` (`?draft=` shows a table design draft's)
pub async fn get_table_owner(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(dq): DraftParam,
) -> AppResult<Json<TableOwner>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let mut tx = pool.begin().await?;
    table::apply_read_draft(&mut tx, &dq, item_type.id).await?;
    let (user, group): (Option<Uuid>, Option<Uuid>) =
        sqlx::query_as("SELECT owner_user_id, owner_group_id FROM item_types WHERE id = $1")
            .bind(item_type.id)
            .fetch_one(&mut *tx)
            .await?;
    let owner = owner_view(
        &mut tx,
        OwnerRef::from_columns(user, group),
        owners::SOURCE_TABLE,
    )
    .await?;
    tx.rollback().await?;
    Ok(Json(TableOwner {
        owner,
        slug: item_type.slug,
    }))
}

pub async fn set_table_owner(
    State(pool): State<PgPool>,
    Extension(policy): Extension<DesignPolicy>,
    Path(slug): Path<String>,
    Query(dq): DraftParam,
    actor: Actor,
    Json(input): Json<SetTableOwner>,
) -> AppResult<Json<TableOwner>> {
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    let op = TableOp::Owner { owner: input.owner };
    let written = table::write(&pool, policy, &dq, item_type.id, &actor, op).await?;
    let mut conn = pool.acquire().await?;
    let owner = owner_view(&mut conn, written.state.owner, owners::SOURCE_TABLE).await?;
    Ok(Json(TableOwner {
        slug: item_type.slug,
        owner,
    }))
}

/// [`set_table_owner`] in the caller's transaction.
pub(crate) async fn apply_table_owner(
    conn: &mut PgConnection,
    item_type_id: Uuid,
    owner: Option<OwnerRef>,
    actor: &Actor,
) -> AppResult<()> {
    if let Some(owner) = owner {
        owners::check_exists(conn, owner, "owner").await?;
    }
    let (slug, before_user, before_group): (String, Option<Uuid>, Option<Uuid>) =
        sqlx::query_as("SELECT slug, owner_user_id, owner_group_id FROM item_types WHERE id = $1")
            .bind(item_type_id)
            .fetch_one(&mut *conn)
            .await?;
    let (user, group) = OwnerRef::columns(owner);
    sqlx::query("UPDATE item_types SET owner_user_id = $1, owner_group_id = $2 WHERE id = $3")
        .bind(user)
        .bind(group)
        .bind(item_type_id)
        .execute(&mut *conn)
        .await?;
    let before = OwnerRef::from_columns(before_user, before_group);
    insert_outbox(
        conn,
        "item_type",
        item_type_id,
        "TABLE_OWNER_CHANGED",
        serde_json::json!({
            "slug": slug, "before": before, "after": owner, "changed_by": actor.name
        }),
    )
    .await?;
    Ok(())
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

    let ids: Vec<Uuid> = items.iter().map(|item| item.id).collect();
    Ok(Json(fetch_hydrated_many(&pool, &ids).await?))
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
