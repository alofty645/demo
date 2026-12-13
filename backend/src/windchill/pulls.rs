//! Scheduled Windchill pulls: whole sets of Windchill objects (every change
//! notice, every part numbered `HX-`, every released document, ...) copied
//! into the read-only Windchill tables on each sync, so dashboards count the
//! whole set and not only the objects someone happened to link.
//!
//! A pull names a kind and up to three conditions that must all match:
//! number prefix, text in the name, and Windchill lifecycle state key. The sync
//! lists the set (read-only GETs, paged) and copies in objects that are new
//! or changed since the last copy; unchanged ones cost no further requests.
//!
//! - `GET /api/windchill/pulls`, `POST` `{ name, type, number_prefix?, name_contains?, state?, max_objects?, enabled? }`
//! - `PATCH|DELETE /api/windchill/pulls/{id}`
//! - `POST /api/windchill/pulls/preview` `{ type, number_prefix?, ... }` → how many objects match now (live)

use axum::{
    extract::{Path, State},
    Extension, Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::client::SetFilter;
use super::{mirror, ObjectKind, WindchillState};
use crate::actor::Actor;
use crate::audit::insert_outbox;
use crate::error::{AppError, AppResult};
use crate::rate_limit::{self, Kind, RateLimits};

const MAX_PULLS: i64 = 20;
const DEFAULT_MAX: i32 = 1000;
const MAX_OBJECTS: i32 = 5000;
const PREVIEW_MAX: usize = 500;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Pull {
    pub id: Uuid,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub number_prefix: Option<String>,
    pub name_contains: Option<String>,
    pub state: Option<String>,
    pub max_objects: i32,
    pub enabled: bool,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_found: Option<i32>,
    pub last_added: Option<i32>,
    pub last_error: Option<String>,
    pub created_by: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const PULL_SELECT: &str = r#"SELECT p.id, p.name, p.kind, p.number_prefix, p.name_contains,
       p.state, p.max_objects, p.enabled, p.last_run_at, p.last_found, p.last_added,
       p.last_error, u.name AS created_by, p.created_at, p.updated_at
FROM windchill_pulls p LEFT JOIN users u ON u.id = p.created_by_id"#;

impl Pull {
    pub fn object_kind(&self) -> Option<ObjectKind> {
        ObjectKind::from_key(&self.kind)
    }

    pub fn set(&self) -> SetFilter {
        SetFilter {
            number_prefix: self.number_prefix.clone(),
            name_contains: self.name_contains.clone(),
            state: self.state.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct PullInput {
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// `null` clears; absent leaves it alone on PATCH
    #[serde(default, deserialize_with = "some_value")]
    pub number_prefix: Option<Option<String>>,
    #[serde(default, deserialize_with = "some_value")]
    pub name_contains: Option<Option<String>>,
    #[serde(default, deserialize_with = "some_value")]
    pub state: Option<Option<String>>,
    pub max_objects: Option<i32>,
    pub enabled: Option<bool>,
}

fn some_value<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Ok(Some(Option::deserialize(d)?))
}

/// A condition's text: trimmed, blank = none, only characters safe in a
/// filter (the same set Windchill numbers use, plus spaces in names).
fn clean_condition(key: &str, v: Option<&str>, spaces: bool) -> AppResult<Option<String>> {
    let Some(v) = v.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let ok = v.chars().count() <= 64
        && v.chars().all(|c| {
            c.is_alphanumeric() || "-_./#".contains(c) || (spaces && (c == ' ' || c == '&'))
        });
    if !ok {
        return Err(AppError::field(
            key,
            "Use up to 64 letters, digits, spaces and - _ . / #",
        ));
    }
    Ok(Some(v.to_string()))
}

struct Clean {
    name: String,
    kind: ObjectKind,
    number_prefix: Option<String>,
    name_contains: Option<String>,
    state: Option<String>,
    max_objects: i32,
    enabled: bool,
}

fn clean(input: &PullInput, base: Option<&Pull>) -> AppResult<Clean> {
    let name = input
        .name
        .as_deref()
        .or(base.map(|b| b.name.as_str()))
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(AppError::field(
            "name",
            "Give the pull a name of up to 120 characters",
        ));
    }
    let kind_key = input
        .kind
        .as_deref()
        .or(base.map(|b| b.kind.as_str()))
        .unwrap_or("part");
    let kind = ObjectKind::from_key(kind_key)
        .ok_or_else(|| AppError::field("type", "Pick part, document or change_notice"))?;
    let pick = |given: &Option<Option<String>>, old: Option<&Option<String>>| -> Option<String> {
        match given {
            Some(v) => v.clone(),
            None => old.cloned().flatten(),
        }
    };
    let number_prefix = clean_condition(
        "number_prefix",
        pick(&input.number_prefix, base.map(|b| &b.number_prefix)).as_deref(),
        false,
    )?;
    let name_contains = clean_condition(
        "name_contains",
        pick(&input.name_contains, base.map(|b| &b.name_contains)).as_deref(),
        true,
    )?;
    let state = clean_condition(
        "state",
        pick(&input.state, base.map(|b| &b.state)).as_deref(),
        false,
    )?
    .map(|s| s.to_uppercase());
    let max_objects = input
        .max_objects
        .or(base.map(|b| b.max_objects))
        .unwrap_or(DEFAULT_MAX);
    if !(1..=MAX_OBJECTS).contains(&max_objects) {
        return Err(AppError::field(
            "max_objects",
            format!("Copy in between 1 and {} objects", MAX_OBJECTS),
        ));
    }
    Ok(Clean {
        name,
        kind,
        number_prefix,
        name_contains,
        state,
        max_objects,
        enabled: input.enabled.or(base.map(|b| b.enabled)).unwrap_or(true),
    })
}

async fn name_taken(conn: &mut PgConnection, name: &str, except: Option<Uuid>) -> AppResult<()> {
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM windchill_pulls WHERE lower(name) = lower($1) AND id IS DISTINCT FROM $2)",
    )
    .bind(name)
    .bind(except)
    .fetch_one(conn)
    .await?;
    if taken {
        return Err(AppError::Conflict(format!(
            "There is already a pull called \"{}\"",
            name
        )));
    }
    Ok(())
}

pub async fn enabled_pulls(pool: &PgPool) -> AppResult<Vec<Pull>> {
    Ok(sqlx::query_as::<_, Pull>(&format!(
        "{} WHERE p.enabled ORDER BY lower(p.name)",
        PULL_SELECT
    ))
    .fetch_all(pool)
    .await?)
}

async fn fetch(pool: &PgPool, id: Uuid) -> AppResult<Pull> {
    sqlx::query_as::<_, Pull>(&format!("{} WHERE p.id = $1", PULL_SELECT))
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound("Pull not found".into()))
}

/// Records how a pull went on its row (called by the sync).
pub async fn record_result(
    pool: &PgPool,
    id: Uuid,
    found: i32,
    added: i32,
    error: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        r#"UPDATE windchill_pulls SET last_run_at = now(), last_found = $2, last_added = $3,
               last_error = $4 WHERE id = $1"#,
    )
    .bind(id)
    .bind(found)
    .bind(added)
    .bind(error)
    .execute(pool)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------- Routes

/// `GET /api/windchill/pulls`
pub async fn list(
    State(pool): State<PgPool>,
    Extension(wc): Extension<WindchillState>,
    _actor: Actor,
) -> AppResult<Json<Vec<Pull>>> {
    wc.client()?;
    Ok(Json(
        sqlx::query_as::<_, Pull>(&format!("{} ORDER BY lower(p.name)", PULL_SELECT))
            .fetch_all(&pool)
            .await?,
    ))
}

/// `POST /api/windchill/pulls`
pub async fn create(
    State(pool): State<PgPool>,
    Extension(wc): Extension<WindchillState>,
    actor: Actor,
    Json(input): Json<PullInput>,
) -> AppResult<Json<Pull>> {
    wc.client()?;
    let c = clean(&input, None)?;
    let table_id = mirror::mirror_table_id(&pool, c.kind).await?;
    let id = Uuid::now_v7();
    let mut tx = pool.begin().await?;
    sqlx::query("LOCK TABLE windchill_pulls IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    name_taken(&mut tx, &c.name, None).await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM windchill_pulls")
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_PULLS {
        return Err(AppError::Conflict(format!(
            "Keep to {} Windchill pulls",
            MAX_PULLS
        )));
    }
    sqlx::query(
        r#"INSERT INTO windchill_pulls (id, name, kind, number_prefix, name_contains, state,
               max_objects, enabled, created_by_id)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)"#,
    )
    .bind(id)
    .bind(&c.name)
    .bind(c.kind.key())
    .bind(&c.number_prefix)
    .bind(&c.name_contains)
    .bind(&c.state)
    .bind(c.max_objects)
    .bind(c.enabled)
    .bind(actor.id)
    .execute(&mut *tx)
    .await?;
    insert_outbox(
        &mut tx,
        "item_type",
        table_id,
        "WINDCHILL_PULL_CREATED",
        json!({ "pull_id": id, "name": c.name, "kind": c.kind.key(), "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(fetch(&pool, id).await?))
}

/// `PATCH /api/windchill/pulls/{id}`
pub async fn update(
    State(pool): State<PgPool>,
    Extension(wc): Extension<WindchillState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Json(input): Json<PullInput>,
) -> AppResult<Json<Pull>> {
    wc.client()?;
    let base = fetch(&pool, id).await?;
    let c = clean(&input, Some(&base))?;
    let table_id = mirror::mirror_table_id(&pool, c.kind).await?;
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT id FROM windchill_pulls WHERE id = $1 FOR UPDATE")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    name_taken(&mut tx, &c.name, Some(id)).await?;
    sqlx::query(
        r#"UPDATE windchill_pulls SET name = $2, kind = $3, number_prefix = $4, name_contains = $5,
               state = $6, max_objects = $7, enabled = $8, updated_at = now()
           WHERE id = $1"#,
    )
    .bind(id)
    .bind(&c.name)
    .bind(c.kind.key())
    .bind(&c.number_prefix)
    .bind(&c.name_contains)
    .bind(&c.state)
    .bind(c.max_objects)
    .bind(c.enabled)
    .execute(&mut *tx)
    .await?;
    insert_outbox(
        &mut tx,
        "item_type",
        table_id,
        "WINDCHILL_PULL_CHANGED",
        json!({ "pull_id": id, "name": c.name, "enabled": c.enabled, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(fetch(&pool, id).await?))
}

/// `DELETE /api/windchill/pulls/{id}`: records it copied in stay.
pub async fn delete(
    State(pool): State<PgPool>,
    Extension(wc): Extension<WindchillState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    wc.client()?;
    let pull = fetch(&pool, id).await?;
    let kind = pull.object_kind().unwrap_or(ObjectKind::Part);
    let table_id = mirror::mirror_table_id(&pool, kind).await?;
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM windchill_pulls WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    insert_outbox(
        &mut tx,
        "item_type",
        table_id,
        "WINDCHILL_PULL_DELETED",
        json!({ "pull_id": id, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "deleted": id })))
}

/// `POST /api/windchill/pulls/preview`: how many objects the conditions match
/// in Windchill now (up to 500), with a few examples. Reads only.
pub async fn preview(
    Extension(wc): Extension<WindchillState>,
    limits: Option<Extension<RateLimits>>,
    actor: Actor,
    Json(input): Json<PullInput>,
) -> AppResult<Json<Value>> {
    rate_limit::check(&limits, Kind::Windchill, actor.id)?;
    let client = wc.client()?;
    let mut input = input;
    input.name.get_or_insert_with(|| "Preview".into());
    let c = clean(&input, None)?;
    let set = SetFilter {
        number_prefix: c.number_prefix,
        name_contains: c.name_contains,
        state: c.state,
    };
    let objects = client
        .list_set(c.kind, &set, PREVIEW_MAX)
        .await
        .map_err(|e| AppError::Upstream(e.to_string()))?;
    Ok(Json(json!({
        "count": objects.len(),
        "more": objects.len() >= PREVIEW_MAX,
        "examples": objects.iter().take(5).map(|o| json!({
            "number": o.number, "name": o.name, "revision": o.revision, "state": o.state
        })).collect::<Vec<_>>(),
    })))
}
