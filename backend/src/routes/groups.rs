//! Groups of people: they can own tables and records and be named in approval
//! steps.
//!
//! - `GET /api/groups` → every group with its members, by name
//! - `POST /api/groups` `{ name, description?, member_ids? }`
//! - `PATCH /api/groups/{id}` `{ name?, description? (null clears), member_ids? }`
//! - `DELETE /api/groups/{id}`: 409 while the group owns a table or record or
//!   is named in an approval flow
//!
//! Groups are settings, not record data: changes write a `GROUP_CHANGED`
//! outbox event and no audit row.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::actor::Actor;
use crate::approvals::Person;
use crate::audit::insert_outbox;
use crate::error::{AppError, AppResult};

const MAX_NAME: usize = 60;
const MAX_DESCRIPTION: usize = 500;

#[derive(Debug, Clone, Serialize)]
pub struct Group {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub members: Vec<Person>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct CreateGroup {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub member_ids: Vec<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateGroup {
    #[serde(default)]
    pub name: Option<String>,
    /// Absent = unchanged, null = cleared
    #[serde(default, deserialize_with = "double_option")]
    pub description: Option<Option<String>>,
    #[serde(default)]
    pub member_ids: Option<Vec<Uuid>>,
}

fn double_option<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Ok(Some(Option::deserialize(d)?))
}

#[derive(sqlx::FromRow)]
struct GroupRow {
    id: Uuid,
    name: String,
    description: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

async fn load_groups(conn: &mut PgConnection, only: Option<Uuid>) -> AppResult<Vec<Group>> {
    let rows = sqlx::query_as::<_, GroupRow>(
        r#"SELECT id, name, description, created_at, updated_at FROM groups
           WHERE $1::uuid IS NULL OR id = $1 ORDER BY lower(name)"#,
    )
    .bind(only)
    .fetch_all(&mut *conn)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let members: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        r#"SELECT m.group_id, u.id, u.name FROM group_members m JOIN users u ON u.id = m.user_id
           WHERE m.group_id = ANY($1) ORDER BY u.name"#,
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| Group {
            members: members
                .iter()
                .filter(|(g, _, _)| *g == r.id)
                .map(|(_, id, name)| Person {
                    id: *id,
                    name: name.clone(),
                })
                .collect(),
            id: r.id,
            name: r.name,
            description: r.description,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
        .collect())
}

async fn load_group(conn: &mut PgConnection, id: Uuid) -> AppResult<Group> {
    load_groups(conn, Some(id))
        .await?
        .pop()
        .ok_or_else(|| AppError::NotFound("Group not found".to_string()))
}

/// Every group with members (for pickers and the Groups page).
pub async fn list_groups(State(pool): State<PgPool>) -> AppResult<Json<Vec<Group>>> {
    let mut conn = pool.acquire().await?;
    Ok(Json(load_groups(&mut conn, None).await?))
}

fn clean_name(name: &str) -> AppResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(AppError::field(
            "name",
            format!("Give the group a name (up to {} characters)", MAX_NAME),
        ));
    }
    Ok(name.to_string())
}

fn clean_description(d: Option<String>) -> AppResult<Option<String>> {
    let d = d.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if d.as_ref()
        .is_some_and(|s| s.chars().count() > MAX_DESCRIPTION)
    {
        return Err(AppError::field(
            "description",
            format!("Keep the description under {} characters", MAX_DESCRIPTION),
        ));
    }
    Ok(d)
}

async fn check_name_free(
    conn: &mut PgConnection,
    name: &str,
    except: Option<Uuid>,
) -> AppResult<()> {
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM groups WHERE lower(name) = lower($1) AND ($2::uuid IS NULL OR id <> $2))",
    )
    .bind(name)
    .bind(except)
    .fetch_one(&mut *conn)
    .await?;
    if taken {
        return Err(AppError::Conflict(format!(
            "There is already a group called \"{}\"",
            name
        )));
    }
    Ok(())
}

async fn set_members(
    conn: &mut PgConnection,
    group_id: Uuid,
    member_ids: &[Uuid],
) -> AppResult<()> {
    let mut ids: Vec<Uuid> = Vec::new();
    for id in member_ids {
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    let known: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE id = ANY($1)")
        .bind(&ids)
        .fetch_one(&mut *conn)
        .await?;
    if known as usize != ids.len() {
        return Err(AppError::field(
            "member_ids",
            "Unknown person in the members",
        ));
    }
    sqlx::query("DELETE FROM group_members WHERE group_id = $1")
        .bind(group_id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("INSERT INTO group_members (group_id, user_id) SELECT $1, unnest($2::uuid[])")
        .bind(group_id)
        .bind(&ids)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn outbox(
    conn: &mut PgConnection,
    group: &Group,
    actor: &Actor,
    change: &str,
) -> AppResult<()> {
    insert_outbox(
        conn,
        "group",
        group.id,
        "GROUP_CHANGED",
        serde_json::json!({
            "change": change,
            "name": group.name,
            "member_ids": group.members.iter().map(|m| m.id).collect::<Vec<_>>(),
            "changed_by": actor.name,
        }),
    )
    .await
}

pub async fn create_group(
    State(pool): State<PgPool>,
    actor: Actor,
    Json(input): Json<CreateGroup>,
) -> AppResult<Json<Group>> {
    let name = clean_name(&input.name)?;
    let description = clean_description(input.description)?;
    let mut tx = pool.begin().await?;
    // One group write at a time keeps the name check honest
    sqlx::query("LOCK TABLE groups IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    check_name_free(&mut tx, &name, None).await?;
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO groups (id, name, description) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(&name)
        .bind(&description)
        .execute(&mut *tx)
        .await?;
    set_members(&mut tx, id, &input.member_ids).await?;
    let group = load_group(&mut tx, id).await?;
    outbox(&mut tx, &group, &actor, "created").await?;
    tx.commit().await?;
    Ok(Json(group))
}

pub async fn update_group(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
    Json(input): Json<UpdateGroup>,
) -> AppResult<Json<Group>> {
    let mut tx = pool.begin().await?;
    sqlx::query("LOCK TABLE groups IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    load_group(&mut tx, id).await?;
    if let Some(name) = &input.name {
        let name = clean_name(name)?;
        check_name_free(&mut tx, &name, Some(id)).await?;
        sqlx::query("UPDATE groups SET name = $1 WHERE id = $2")
            .bind(&name)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(description) = input.description {
        let description = clean_description(description)?;
        sqlx::query("UPDATE groups SET description = $1 WHERE id = $2")
            .bind(&description)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(member_ids) = &input.member_ids {
        set_members(&mut tx, id, member_ids).await?;
    }
    sqlx::query("UPDATE groups SET updated_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let group = load_group(&mut tx, id).await?;
    outbox(&mut tx, &group, &actor, "updated").await?;
    tx.commit().await?;
    Ok(Json(group))
}

pub async fn delete_group(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
) -> AppResult<StatusCode> {
    let mut tx = pool.begin().await?;
    sqlx::query("LOCK TABLE groups IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let group = load_group(&mut tx, id).await?;
    let (tables, records, flows): (Vec<String>, i64, Vec<String>) = sqlx::query_as(
        r#"SELECT
             COALESCE((SELECT array_agg(name ORDER BY name) FROM item_types WHERE owner_group_id = $1), '{}'),
             (SELECT COUNT(*) FROM items WHERE owner_group_id = $1 AND is_latest),
             COALESCE((SELECT array_agg(DISTINCT t.name) FROM approval_steps s
                       JOIN item_types t ON t.id = s.item_type_id WHERE $1 = ANY(s.group_ids)), '{}')"#,
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let mut uses = Vec::new();
    if !tables.is_empty() {
        uses.push(format!("owns the {} table(s)", tables.join(", ")));
    }
    if records > 0 {
        uses.push(format!("owns {} record(s)", records));
    }
    if !flows.is_empty() {
        uses.push(format!("approves in the {} flow(s)", flows.join(", ")));
    }
    if !uses.is_empty() {
        return Err(AppError::Conflict(format!(
            "\"{}\" is still in use: it {}. Change those first.",
            group.name,
            uses.join("; ")
        )));
    }
    // Older revisions may still name it as owner; they fall back to the table's
    sqlx::query("UPDATE items SET owner_group_id = NULL WHERE owner_group_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    outbox(&mut tx, &group, &actor, "deleted").await?;
    sqlx::query("DELETE FROM groups WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
