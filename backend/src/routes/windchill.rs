//! Windchill endpoints: connection status and sync runs, live search, turning
//! a Windchill number into a linkable record, and adding a Windchill column.

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Extension, Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::Actor;
use crate::error::{AppError, AppResult};
use crate::models::{CreateFieldDefinition, FieldDefinition};
use crate::rate_limit::{self, Kind, RateLimits};
use crate::routes::item_types::create_field_internal;
use crate::routes::items::hydrate::get_item_type_by_slug;
use crate::windchill::{
    self, client::MAX_SEARCH, mirror, sync, table_for_kind, ObjectKind, WindchillState,
};

fn kind_param(value: Option<&str>) -> AppResult<ObjectKind> {
    let key = value.unwrap_or("part");
    ObjectKind::from_key(key)
        .ok_or_else(|| AppError::field("type", "Must be part, document or change_notice"))
}

/// `GET /api/windchill/status`: whether Windchill is connected, its tables,
/// and the latest sync runs.
pub async fn status(
    State(pool): State<PgPool>,
    Extension(wc): Extension<WindchillState>,
    _actor: Actor,
) -> AppResult<Json<Value>> {
    let mut tables = Vec::new();
    for kind in ObjectKind::ALL {
        if let Some(t) = table_for_kind(&pool, kind).await? {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM items WHERE item_type_id = $1 AND is_latest",
            )
            .bind(t.id)
            .fetch_one(&pool)
            .await?;
            tables.push(json!({
                "kind": kind.key(), "slug": t.slug, "name": t.name, "record_count": count
            }));
        }
    }
    let runs = sync::recent_runs(&pool, 5).await?;
    let running = runs.first().is_some_and(|r| r.status == "running");
    Ok(Json(json!({
        "enabled": wc.0.is_some(),
        "server": wc.0.as_ref().map(|c| c.config.server_label()),
        "sync_minutes": wc.0.as_ref().map(|c| c.config.sync_minutes),
        "running": running,
        "last_run": runs.first(),
        "recent_runs": runs,
        "tables": tables,
    })))
}

#[derive(Deserialize)]
pub struct SearchQuery {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub q: String,
    pub limit: Option<usize>,
}

/// `GET /api/windchill/search?type=part&q=`: live search in Windchill. Each
/// hit carries `item_id` when the object is already mirrored here.
pub async fn search(
    State(pool): State<PgPool>,
    Extension(wc): Extension<WindchillState>,
    limits: Option<Extension<RateLimits>>,
    actor: Actor,
    Query(query): Query<SearchQuery>,
) -> AppResult<Json<Vec<Value>>> {
    rate_limit::check(&limits, Kind::Windchill, actor.id)?;
    let kind = kind_param(query.kind.as_deref())?;
    let client = wc.client()?;
    let hits = client
        .search(kind, &query.q, query.limit.unwrap_or(20).min(MAX_SEARCH))
        .await?;
    let mirrored: Vec<(String, Uuid)> = match table_for_kind(&pool, kind).await? {
        Some(t) => {
            let numbers: Vec<String> = hits.iter().map(|h| h.number.clone()).collect();
            sqlx::query_as(
                "SELECT item_code, id FROM items WHERE item_type_id = $1 AND is_latest AND item_code = ANY($2)",
            )
            .bind(t.id)
            .bind(&numbers)
            .fetch_all(&pool)
            .await?
        }
        None => Vec::new(),
    };
    Ok(Json(
        hits.into_iter()
            .map(|h| {
                let item_id = mirrored
                    .iter()
                    .find(|(n, _)| *n == h.number)
                    .map(|(_, id)| *id);
                json!({
                    "kind": h.kind.key(),
                    "number": h.number,
                    "name": h.name,
                    "revision": h.revision,
                    "state": h.state,
                    "url": (!h.id.is_empty()).then(|| client.config.object_page(&h.id)),
                    "item_id": item_id,
                })
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
pub struct ResolveInput {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub number: String,
}

/// `POST /api/windchill/resolve { type, number }`: reads the object from
/// Windchill and returns the id of its read-only record, creating or
/// refreshing that record. 404 if Windchill has no such object.
pub async fn resolve(
    State(pool): State<PgPool>,
    Extension(wc): Extension<WindchillState>,
    limits: Option<Extension<RateLimits>>,
    actor: Actor,
    Json(input): Json<ResolveInput>,
) -> AppResult<Json<Value>> {
    rate_limit::check(&limits, Kind::Windchill, actor.id)?;
    let kind = kind_param(input.kind.as_deref())?;
    let client = wc.client()?;
    let (update, object) = mirror::resolve(&pool, client, kind, &input.number).await?;
    Ok(Json(json!({
        "item_id": update.item_id,
        "created": update.created,
        "kind": kind.key(),
        "number": object.number,
        "name": object.name,
        "revision": object.revision,
        "state": object.state,
        "url": (!object.id.is_empty()).then(|| client.config.object_page(&object.id)),
    })))
}

/// `POST /api/windchill/sync`: starts a sync in the background (202 with the
/// run id); `GET /api/windchill/status` shows its progress. 409 if one is running.
pub async fn start_sync(
    State(pool): State<PgPool>,
    Extension(wc): Extension<WindchillState>,
    limits: Option<Extension<RateLimits>>,
    actor: Actor,
) -> AppResult<(StatusCode, Json<Value>)> {
    rate_limit::check(&limits, Kind::Windchill, actor.id)?;
    let client = wc.client()?.clone();
    let run_id = sync::start_run(&pool, "manual", Some(&actor))
        .await?
        .ok_or_else(|| AppError::Conflict("A Windchill sync is already running".into()))?;
    let task_pool = pool.clone();
    tokio::spawn(async move { sync::execute_run(&task_pool, &client, run_id).await });
    Ok((StatusCode::ACCEPTED, Json(json!({ "run_id": run_id }))))
}

/// `GET /api/windchill/runs/{id}`
pub async fn get_run(
    State(pool): State<PgPool>,
    Path(run_id): Path<Uuid>,
    _actor: Actor,
) -> AppResult<Json<sync::SyncRun>> {
    sync::get_run(&pool, run_id)
        .await
        .map(Json)
        .map_err(|e| match e {
            AppError::Database(sqlx::Error::RowNotFound) => {
                AppError::NotFound("No such sync run".into())
            }
            other => other,
        })
}

#[derive(Deserialize)]
pub struct WindchillColumnInput {
    /// Column name, e.g. "Windchill part"
    pub name: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// Windchill values to show next to it, as extra read-only columns:
    /// keys of the Windchill table (`wc_revision`, `state`, ...)
    #[serde(default)]
    pub show: Vec<String>,
    #[serde(default)]
    pub allow_multiple: bool,
}

/// `POST /api/item-types/{slug}/windchill-columns`: adds a Windchill
/// reference column (a link to the Windchill table) and, for each value in
/// `show`, a lookup column beside it, in one transaction.
pub async fn create_windchill_column(
    State(pool): State<PgPool>,
    Extension(wc): Extension<WindchillState>,
    Path(slug): Path<String>,
    _actor: Actor,
    Json(input): Json<WindchillColumnInput>,
) -> AppResult<Json<Vec<FieldDefinition>>> {
    wc.client()?;
    let kind = kind_param(input.kind.as_deref())?;
    let item_type = get_item_type_by_slug(&pool, &slug).await?;
    windchill::ensure_writable(&item_type)?;
    let name = input.name.trim();
    if name.is_empty() || name.len() > 60 {
        return Err(AppError::field(
            "name",
            "Give the column a name (up to 60 characters)",
        ));
    }
    let columns = kind.columns();
    for key in &input.show {
        if key == "name" || !columns.iter().any(|(k, _)| k == key) {
            return Err(AppError::field(
                "show",
                format!("'{}' is not a Windchill value you can show", key),
            ));
        }
    }
    let target = mirror::mirror_table_id(&pool, kind).await?;

    let mut tx = pool.begin().await?;
    let max_order: Option<i32> = sqlx::query_scalar(
        "SELECT MAX(display_order) FROM field_definitions WHERE item_type_id = $1",
    )
    .bind(item_type.id)
    .fetch_one(&mut *tx)
    .await?;
    let mut order = max_order.unwrap_or(-1) + 1;
    let link = create_field_internal(
        &mut tx,
        item_type.id,
        CreateFieldDefinition {
            name: name.to_string(),
            data_type: "record_link".into(),
            config: json!({
                "target_item_type_id": target.to_string(),
                "display_field_key": "name",
                "allow_multiple": input.allow_multiple,
            }),
            is_required: false,
            display_order: Some(order),
        },
        order,
    )
    .await?;
    let mut fields = vec![link.clone()];
    for (key, col_name) in columns
        .iter()
        .filter(|(k, _)| input.show.contains(&k.to_string()))
    {
        order += 1;
        let field = create_field_internal(
            &mut tx,
            item_type.id,
            CreateFieldDefinition {
                name: format!("{} {}", name, col_name.to_lowercase()),
                data_type: "lookup".into(),
                config: json!({ "link_field_key": link.key, "target_field_key": key }),
                is_required: false,
                display_order: Some(order),
            },
            order,
        )
        .await?;
        fields.push(field);
    }
    tx.commit().await?;
    Ok(Json(fields))
}
