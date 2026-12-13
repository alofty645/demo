//! Scheduled reports on shared dashboards.
//!
//! A report schedule says when (daily, weekdays, weekly or monthly at a local
//! time in a time zone) to keep a snapshot of a shared dashboard, worked out
//! with the schedule's own dashboard filters. A snapshot stores the dashboard
//! exactly as the API would have returned it then (every chart's data), so it
//! reads the same later however the records change. Anyone can also keep a
//! snapshot by hand.
//!
//! Delivery: there is no mail setup yet, so every snapshot is kept in the app
//! and its owner gets an in-app notification. Recipients are saved with the
//! schedule for when IT provides mail settings (`delivery` is `off` until then).
//!
//! The scheduler ([`spawn_scheduler`]) checks once a minute; [`run_due`] does
//! one pass and is what tests call. Each due schedule is claimed with
//! `FOR UPDATE SKIP LOCKED`, so several API processes never run it twice.

use std::time::Duration;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::engine::{parse_filters, Filter};
use super::resolve_tz;
use super::shared;
use crate::actor::Actor;
use crate::audit::insert_outbox;
use crate::error::{AppError, AppResult};

const MAX_NAME: usize = 120;
const MAX_RECIPIENTS: usize = 20;
const MAX_SCHEDULES: i64 = 20;
/// Snapshots kept per dashboard; older ones are removed as new ones are taken.
pub const KEEP_SNAPSHOTS: i64 = 60;
const FREQUENCIES: [&str; 4] = ["daily", "weekdays", "weekly", "monthly"];
const DELIVERY_OFF_NOTE: &str =
    "Email is not set up yet, so the report is kept here in the app. Recipients will get it once IT connects mail.";

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Schedule {
    pub id: Uuid,
    pub dashboard_id: Uuid,
    pub name: String,
    pub frequency: String,
    pub time_of_day: String,
    pub weekday: Option<i16>,
    pub day_of_month: Option<i16>,
    pub timezone: String,
    pub filters: Value,
    pub recipients: Vec<String>,
    pub enabled: bool,
    pub next_run_at: Option<DateTime<Utc>>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub created_by: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const SCHEDULE_SELECT: &str = r#"SELECT s.id, s.dashboard_id, s.name, s.frequency, s.time_of_day,
       s.weekday, s.day_of_month, s.timezone, s.filters, s.recipients, s.enabled,
       s.next_run_at, s.last_run_at, s.last_error, u.name AS created_by, s.created_at, s.updated_at
FROM report_schedules s LEFT JOIN users u ON u.id = s.created_by_id"#;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct SnapshotInfo {
    pub id: Uuid,
    pub dashboard_id: Uuid,
    pub schedule_id: Option<Uuid>,
    pub schedule_name: Option<String>,
    pub title: String,
    pub filters: Value,
    pub timezone: String,
    pub delivery: String,
    pub delivery_note: Option<String>,
    /// Who kept it; `None` when the scheduler took it
    pub created_by: Option<String>,
    pub created_at: DateTime<Utc>,
}

const SNAPSHOT_SELECT: &str = r#"SELECT n.id, n.dashboard_id, n.schedule_id, s.name AS schedule_name,
       n.title, n.filters, n.timezone, n.delivery, n.delivery_note, u.name AS created_by, n.created_at
FROM report_snapshots n
LEFT JOIN report_schedules s ON s.id = n.schedule_id
LEFT JOIN users u ON u.id = n.created_by_id"#;

#[derive(Serialize)]
pub struct Snapshot {
    #[serde(flatten)]
    pub info: SnapshotInfo,
    pub content: Value,
}

#[derive(Debug, Deserialize)]
pub struct ScheduleInput {
    pub name: Option<String>,
    pub frequency: Option<String>,
    pub time_of_day: Option<String>,
    pub weekday: Option<i16>,
    pub day_of_month: Option<i16>,
    pub timezone: Option<String>,
    pub filters: Option<Value>,
    pub recipients: Option<Vec<String>>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct SnapshotInput {
    #[serde(default)]
    pub filters: Value,
    pub timezone: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SnapshotQuery {
    pub limit: Option<i64>,
}

/// A schedule's when, checked.
struct When {
    frequency: String,
    time_of_day: String,
    weekday: Option<i16>,
    day_of_month: Option<i16>,
    timezone: String,
}

fn clean_name(name: Option<&str>) -> AppResult<String> {
    let name = name.map(str::trim).unwrap_or_default();
    if name.is_empty() {
        return Err(AppError::field("name", "Give the report a name"));
    }
    if name.chars().count() > MAX_NAME {
        return Err(AppError::field(
            "name",
            format!("Keep the name to {} characters", MAX_NAME),
        ));
    }
    Ok(name.to_string())
}

fn clean_time(t: &str) -> AppResult<String> {
    let t = t.trim();
    let ok = t.len() == 5
        && t.as_bytes()[2] == b':'
        && t[..2].parse::<u8>().is_ok_and(|h| h < 24)
        && t[3..].parse::<u8>().is_ok_and(|m| m < 60);
    if !ok {
        return Err(AppError::field("time_of_day", "Give a time like 07:30"));
    }
    Ok(t.to_string())
}

fn clean_recipients(list: &[String]) -> AppResult<Vec<String>> {
    if list.len() > MAX_RECIPIENTS {
        return Err(AppError::field(
            "recipients",
            format!("Send to at most {} people", MAX_RECIPIENTS),
        ));
    }
    let mut out: Vec<String> = Vec::new();
    for r in list {
        let r = r.trim().to_lowercase();
        if r.is_empty() {
            continue;
        }
        let valid = r.len() <= 254
            && !r.contains(char::is_whitespace)
            && r.split_once('@').is_some_and(|(user, domain)| {
                !user.is_empty() && domain.contains('.') && !domain.starts_with('.')
            });
        if !valid {
            return Err(AppError::field(
                "recipients",
                format!("'{}' isn't an email address", r),
            ));
        }
        if !out.contains(&r) {
            out.push(r);
        }
    }
    Ok(out)
}

async fn clean_when(
    pool: &PgPool,
    input: &ScheduleInput,
    base: Option<&Schedule>,
) -> AppResult<When> {
    let frequency = input
        .frequency
        .clone()
        .or_else(|| base.map(|b| b.frequency.clone()))
        .unwrap_or_else(|| "weekly".into());
    if !FREQUENCIES.contains(&frequency.as_str()) {
        return Err(AppError::field(
            "frequency",
            "Pick daily, weekdays, weekly or monthly",
        ));
    }
    let time_of_day = clean_time(
        input
            .time_of_day
            .as_deref()
            .or(base.map(|b| b.time_of_day.as_str()))
            .unwrap_or("08:00"),
    )?;
    let weekday = if frequency == "weekly" {
        let d = input.weekday.or(base.and_then(|b| b.weekday)).unwrap_or(1);
        if !(1..=7).contains(&d) {
            return Err(AppError::field(
                "weekday",
                "Pick a day, 1 (Monday) to 7 (Sunday)",
            ));
        }
        Some(d)
    } else {
        None
    };
    let day_of_month = if frequency == "monthly" {
        let d = input
            .day_of_month
            .or(base.and_then(|b| b.day_of_month))
            .unwrap_or(1);
        if !(1..=28).contains(&d) {
            return Err(AppError::field(
                "day_of_month",
                "Pick a day from 1 to 28, so every month has it",
            ));
        }
        Some(d)
    } else {
        None
    };
    let asked = input
        .timezone
        .as_deref()
        .or(base.map(|b| b.timezone.as_str()))
        .unwrap_or("UTC");
    let timezone = resolve_tz(pool, Some(asked)).await?;
    if timezone != asked.trim() {
        return Err(AppError::field(
            "timezone",
            "That isn't a time zone we know",
        ));
    }
    Ok(When {
        frequency,
        time_of_day,
        weekday,
        day_of_month,
        timezone,
    })
}

/// The first run of a schedule after `after`, at its local time in its time
/// zone (Postgres does the daylight-saving arithmetic).
pub async fn next_run(
    conn: &mut PgConnection,
    frequency: &str,
    time_of_day: &str,
    weekday: Option<i16>,
    day_of_month: Option<i16>,
    timezone: &str,
    after: DateTime<Utc>,
) -> AppResult<DateTime<Utc>> {
    let next: Option<DateTime<Utc>> = sqlx::query_scalar(
        r#"SELECT min((d::date + $2::time) AT TIME ZONE $5)
           FROM generate_series(($6 AT TIME ZONE $5)::date, ($6 AT TIME ZONE $5)::date + 40, interval '1 day') d
           WHERE (d::date + $2::time) AT TIME ZONE $5 > $6
             AND CASE $1
                   WHEN 'daily' THEN TRUE
                   WHEN 'weekdays' THEN extract(isodow FROM d) BETWEEN 1 AND 5
                   WHEN 'weekly' THEN extract(isodow FROM d) = $3
                   WHEN 'monthly' THEN extract(day FROM d) = $4
                 END"#,
    )
    .bind(frequency)
    .bind(time_of_day)
    .bind(weekday.map(i32::from))
    .bind(day_of_month.map(i32::from))
    .bind(timezone)
    .bind(after)
    .fetch_one(conn)
    .await?;
    next.ok_or_else(|| AppError::Internal(anyhow::anyhow!("No next run for {frequency}")))
}

/// Filters for a schedule or snapshot: parsed, and checked by working the
/// dashboard out with them (unknown columns are refused).
async fn checked_filters(pool: &PgPool, dashboard_id: Uuid, raw: &Value) -> AppResult<Vec<Filter>> {
    let filters = parse_filters(raw).map_err(|m| AppError::field("filters", m))?;
    shared::build(pool, dashboard_id, "UTC", &filters).await?;
    Ok(filters)
}

async fn dashboard_exists(pool: &PgPool, id: Uuid) -> AppResult<()> {
    let found: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM dashboards WHERE id = $1)")
        .bind(id)
        .fetch_one(pool)
        .await?;
    if !found {
        return Err(AppError::NotFound("Dashboard not found".into()));
    }
    Ok(())
}

async fn fetch_schedule(pool: &PgPool, dashboard_id: Uuid, id: Uuid) -> AppResult<Schedule> {
    sqlx::query_as::<_, Schedule>(&format!(
        "{} WHERE s.id = $1 AND s.dashboard_id = $2",
        SCHEDULE_SELECT
    ))
    .bind(id)
    .bind(dashboard_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Report schedule not found".into()))
}

async fn name_taken(
    conn: &mut PgConnection,
    dashboard_id: Uuid,
    name: &str,
    except: Option<Uuid>,
) -> AppResult<()> {
    let taken: bool = sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM report_schedules
           WHERE dashboard_id = $1 AND lower(name) = lower($2) AND id IS DISTINCT FROM $3)"#,
    )
    .bind(dashboard_id)
    .bind(name)
    .bind(except)
    .fetch_one(conn)
    .await?;
    if taken {
        return Err(AppError::Conflict(format!(
            "This dashboard already has a report called \"{}\"",
            name
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------- Schedules

/// `GET /api/dashboards/{id}/schedules`
pub async fn list_schedules(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Vec<Schedule>>> {
    dashboard_exists(&pool, id).await?;
    Ok(Json(
        sqlx::query_as::<_, Schedule>(&format!(
            "{} WHERE s.dashboard_id = $1 ORDER BY lower(s.name)",
            SCHEDULE_SELECT
        ))
        .bind(id)
        .fetch_all(&pool)
        .await?,
    ))
}

/// `POST /api/dashboards/{id}/schedules` `{ name, frequency, time_of_day,
/// weekday?, day_of_month?, timezone, filters?, recipients?, enabled? }`
pub async fn create_schedule(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Json(input): Json<ScheduleInput>,
) -> AppResult<Json<Schedule>> {
    dashboard_exists(&pool, id).await?;
    let name = clean_name(input.name.as_deref())?;
    let when = clean_when(&pool, &input, None).await?;
    let filters =
        checked_filters(&pool, id, input.filters.as_ref().unwrap_or(&Value::Null)).await?;
    let recipients = clean_recipients(input.recipients.as_deref().unwrap_or_default())?;
    let enabled = input.enabled.unwrap_or(true);
    let schedule_id = Uuid::now_v7();

    let mut tx = pool.begin().await?;
    sqlx::query("SELECT id FROM dashboards WHERE id = $1 FOR UPDATE")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    name_taken(&mut tx, id, &name, None).await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM report_schedules WHERE dashboard_id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= MAX_SCHEDULES {
        return Err(AppError::Conflict(format!(
            "A dashboard has at most {} report schedules",
            MAX_SCHEDULES
        )));
    }
    let next = if enabled {
        Some(
            next_run(
                &mut tx,
                &when.frequency,
                &when.time_of_day,
                when.weekday,
                when.day_of_month,
                &when.timezone,
                Utc::now(),
            )
            .await?,
        )
    } else {
        None
    };
    sqlx::query(
        r#"INSERT INTO report_schedules (id, dashboard_id, name, frequency, time_of_day, weekday,
               day_of_month, timezone, filters, recipients, enabled, next_run_at, created_by_id)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)"#,
    )
    .bind(schedule_id)
    .bind(id)
    .bind(&name)
    .bind(&when.frequency)
    .bind(&when.time_of_day)
    .bind(when.weekday)
    .bind(when.day_of_month)
    .bind(&when.timezone)
    .bind(json!(filters))
    .bind(&recipients)
    .bind(enabled)
    .bind(next)
    .bind(actor.id)
    .execute(&mut *tx)
    .await?;
    insert_outbox(
        &mut tx,
        "dashboard",
        id,
        "REPORT_SCHEDULE_CREATED",
        json!({ "schedule_id": schedule_id, "name": name, "frequency": when.frequency, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(fetch_schedule(&pool, id, schedule_id).await?))
}

/// `PATCH /api/dashboards/{id}/schedules/{schedule_id}` (any of the create fields)
pub async fn update_schedule(
    State(pool): State<PgPool>,
    actor: Actor,
    Path((id, schedule_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<ScheduleInput>,
) -> AppResult<Json<Schedule>> {
    let base = fetch_schedule(&pool, id, schedule_id).await?;
    let name = match &input.name {
        Some(n) => clean_name(Some(n))?,
        None => base.name.clone(),
    };
    let when = clean_when(&pool, &input, Some(&base)).await?;
    let filters = match &input.filters {
        Some(f) => json!(checked_filters(&pool, id, f).await?),
        None => base.filters.clone(),
    };
    let recipients = match &input.recipients {
        Some(r) => clean_recipients(r)?,
        None => base.recipients.clone(),
    };
    let enabled = input.enabled.unwrap_or(base.enabled);

    let mut tx = pool.begin().await?;
    sqlx::query("SELECT id FROM report_schedules WHERE id = $1 FOR UPDATE")
        .bind(schedule_id)
        .execute(&mut *tx)
        .await?;
    name_taken(&mut tx, id, &name, Some(schedule_id)).await?;
    let next = if enabled {
        Some(
            next_run(
                &mut tx,
                &when.frequency,
                &when.time_of_day,
                when.weekday,
                when.day_of_month,
                &when.timezone,
                Utc::now(),
            )
            .await?,
        )
    } else {
        None
    };
    sqlx::query(
        r#"UPDATE report_schedules SET name = $2, frequency = $3, time_of_day = $4, weekday = $5,
               day_of_month = $6, timezone = $7, filters = $8, recipients = $9, enabled = $10,
               next_run_at = $11, updated_at = now()
           WHERE id = $1"#,
    )
    .bind(schedule_id)
    .bind(&name)
    .bind(&when.frequency)
    .bind(&when.time_of_day)
    .bind(when.weekday)
    .bind(when.day_of_month)
    .bind(&when.timezone)
    .bind(&filters)
    .bind(&recipients)
    .bind(enabled)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    insert_outbox(
        &mut tx,
        "dashboard",
        id,
        "REPORT_SCHEDULE_CHANGED",
        json!({ "schedule_id": schedule_id, "name": name, "enabled": enabled, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(fetch_schedule(&pool, id, schedule_id).await?))
}

/// `DELETE /api/dashboards/{id}/schedules/{schedule_id}`: snapshots it took stay.
pub async fn delete_schedule(
    State(pool): State<PgPool>,
    actor: Actor,
    Path((id, schedule_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    fetch_schedule(&pool, id, schedule_id).await?;
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM report_schedules WHERE id = $1")
        .bind(schedule_id)
        .execute(&mut *tx)
        .await?;
    insert_outbox(
        &mut tx,
        "dashboard",
        id,
        "REPORT_SCHEDULE_DELETED",
        json!({ "schedule_id": schedule_id, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "deleted": schedule_id })))
}

/// `POST /api/dashboards/{id}/schedules/{schedule_id}/run`: take the report
/// now (the schedule's next time stays as it was).
pub async fn run_schedule_now(
    State(pool): State<PgPool>,
    actor: Actor,
    Path((id, schedule_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<SnapshotInfo>> {
    let schedule = fetch_schedule(&pool, id, schedule_id).await?;
    let filters = parse_filters(&schedule.filters).map_err(|m| AppError::field("filters", m))?;
    let mut tx = pool.begin().await?;
    let snapshot_id = take_snapshot(
        &pool,
        &mut tx,
        id,
        Some(&schedule),
        &filters,
        &schedule.timezone,
        Some(&actor),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(snapshot_info(&pool, snapshot_id).await?))
}

// ---------------------------------------------------------------- Snapshots

/// Works the dashboard out now and keeps it; notifies the schedule's owner
/// (not when they took it themselves). Old snapshots past [`KEEP_SNAPSHOTS`]
/// go. Writes in `tx`; reads the records through `pool`.
async fn take_snapshot(
    pool: &PgPool,
    tx: &mut PgConnection,
    dashboard_id: Uuid,
    schedule: Option<&Schedule>,
    filters: &[Filter],
    tz: &str,
    actor: Option<&Actor>,
) -> AppResult<Uuid> {
    let dashboard = shared::build(pool, dashboard_id, tz, filters).await?;
    let title = dashboard.info.name.clone();
    let content = serde_json::to_value(&dashboard)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("snapshot content: {e}")))?;
    let recipients = schedule
        .map(|s| s.recipients.as_slice())
        .unwrap_or_default();
    let (delivery, note) = ("off", (!recipients.is_empty()).then_some(DELIVERY_OFF_NOTE));
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO report_snapshots (id, dashboard_id, schedule_id, title, filters, timezone,
               content, delivery, delivery_note, created_by_id)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"#,
    )
    .bind(id)
    .bind(dashboard_id)
    .bind(schedule.map(|s| s.id))
    .bind(&title)
    .bind(json!(filters))
    .bind(tz)
    .bind(&content)
    .bind(delivery)
    .bind(note)
    .bind(actor.map(|a| a.id))
    .execute(&mut *tx)
    .await?;

    // The schedule's owner hears the report is ready (unless they just took it)
    if let Some(schedule) = schedule {
        let owner: Option<Uuid> =
            sqlx::query_scalar("SELECT created_by_id FROM report_schedules WHERE id = $1")
                .bind(schedule.id)
                .fetch_one(&mut *tx)
                .await?;
        if let Some(owner) = owner.filter(|o| actor.is_none_or(|a| a.id != *o)) {
            sqlx::query(
                r#"INSERT INTO notifications (id, user_id, kind, snapshot_id, title, body, actor_name, created_at)
                   VALUES ($1, $2, 'report_ready', $3, $4, $5, $6, now())"#,
            )
            .bind(Uuid::now_v7())
            .bind(owner)
            .bind(id)
            .bind(format!("Report ready: {}", schedule.name))
            .bind(format!("{} as of now", title))
            .bind(actor.map(|a| a.name.as_str()).unwrap_or("Report scheduler"))
            .execute(&mut *tx)
            .await?;
        }
    }

    sqlx::query(
        r#"DELETE FROM report_snapshots WHERE dashboard_id = $1 AND id NOT IN (
               SELECT id FROM report_snapshots WHERE dashboard_id = $1
               ORDER BY created_at DESC, id DESC LIMIT $2)"#,
    )
    .bind(dashboard_id)
    .bind(KEEP_SNAPSHOTS)
    .execute(&mut *tx)
    .await?;
    insert_outbox(
        &mut *tx,
        "dashboard",
        dashboard_id,
        "REPORT_SNAPSHOT_TAKEN",
        json!({
            "snapshot_id": id,
            "schedule_id": schedule.map(|s| s.id),
            "recipients": recipients,
            "delivery": delivery,
            "by": actor.map(|a| a.id),
        }),
    )
    .await?;
    Ok(id)
}

async fn snapshot_info(pool: &PgPool, id: Uuid) -> AppResult<SnapshotInfo> {
    sqlx::query_as::<_, SnapshotInfo>(&format!("{} WHERE n.id = $1", SNAPSHOT_SELECT))
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound("Report not found".into()))
}

/// `GET /api/dashboards/{id}/snapshots?limit=` → newest first, without content.
pub async fn list_snapshots(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Query(query): Query<SnapshotQuery>,
) -> AppResult<Json<Vec<SnapshotInfo>>> {
    dashboard_exists(&pool, id).await?;
    let limit = query
        .limit
        .unwrap_or(KEEP_SNAPSHOTS)
        .clamp(1, KEEP_SNAPSHOTS);
    Ok(Json(
        sqlx::query_as::<_, SnapshotInfo>(&format!(
            "{} WHERE n.dashboard_id = $1 ORDER BY n.created_at DESC, n.id DESC LIMIT $2",
            SNAPSHOT_SELECT
        ))
        .bind(id)
        .bind(limit)
        .fetch_all(&pool)
        .await?,
    ))
}

/// `POST /api/dashboards/{id}/snapshots` `{ filters?, timezone? }`: keep the
/// dashboard as it is now.
pub async fn create_snapshot(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Json(input): Json<SnapshotInput>,
) -> AppResult<Json<SnapshotInfo>> {
    dashboard_exists(&pool, id).await?;
    let tz = resolve_tz(&pool, input.timezone.as_deref()).await?;
    let filters = parse_filters(&input.filters).map_err(|m| AppError::field("filters", m))?;
    let mut tx = pool.begin().await?;
    let snapshot_id = take_snapshot(&pool, &mut tx, id, None, &filters, &tz, Some(&actor)).await?;
    tx.commit().await?;
    Ok(Json(snapshot_info(&pool, snapshot_id).await?))
}

/// `GET /api/snapshots/{id}` → the snapshot with the dashboard as it was.
pub async fn get_snapshot(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Snapshot>> {
    let info = snapshot_info(&pool, id).await?;
    let content: Value = sqlx::query_scalar("SELECT content FROM report_snapshots WHERE id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await?;
    Ok(Json(Snapshot { info, content }))
}

/// `DELETE /api/snapshots/{id}`
pub async fn delete_snapshot(
    State(pool): State<PgPool>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let info = snapshot_info(&pool, id).await?;
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM report_snapshots WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    insert_outbox(
        &mut tx,
        "dashboard",
        info.dashboard_id,
        "REPORT_SNAPSHOT_DELETED",
        json!({ "snapshot_id": id, "by": actor.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "deleted": id })))
}

// ---------------------------------------------------------------- Scheduler

/// Runs every schedule that is due, one at a time; returns how many ran.
/// A schedule that fails keeps its error and moves on to its next time.
pub async fn run_due(pool: &PgPool) -> AppResult<usize> {
    let mut ran = 0;
    // Bounded so a flood of due schedules can't hold the loop forever
    for _ in 0..100 {
        let mut tx = pool.begin().await?;
        let due: Option<Schedule> = sqlx::query_as::<_, Schedule>(&format!(
            r#"{} WHERE s.id = (
                   SELECT id FROM report_schedules
                   WHERE enabled AND next_run_at <= now()
                   ORDER BY next_run_at LIMIT 1 FOR UPDATE SKIP LOCKED)"#,
            SCHEDULE_SELECT
        ))
        .fetch_optional(&mut *tx)
        .await?;
        let Some(schedule) = due else {
            return Ok(ran);
        };
        // Missed runs (the API was down) collapse into this one
        let next = next_run(
            &mut tx,
            &schedule.frequency,
            &schedule.time_of_day,
            schedule.weekday,
            schedule.day_of_month,
            &schedule.timezone,
            Utc::now(),
        )
        .await?;
        let filters = parse_filters(&schedule.filters).unwrap_or_default();
        sqlx::query("SAVEPOINT report_run")
            .execute(&mut *tx)
            .await?;
        let error = match take_snapshot(
            pool,
            &mut tx,
            schedule.dashboard_id,
            Some(&schedule),
            &filters,
            &schedule.timezone,
            None,
        )
        .await
        {
            Ok(_) => None,
            Err(e) => {
                sqlx::query("ROLLBACK TO SAVEPOINT report_run")
                    .execute(&mut *tx)
                    .await?;
                tracing::warn!("Report schedule {} failed: {e:?}", schedule.id);
                Some(match e {
                    AppError::Validation(details) => details
                        .into_values()
                        .next()
                        .unwrap_or_else(|| "The dashboard couldn't be worked out".into()),
                    AppError::NotFound(m) => m,
                    _ => "The report couldn't be made; see the API log".into(),
                })
            }
        };
        sqlx::query(
            r#"UPDATE report_schedules SET next_run_at = $2, last_run_at = now(), last_error = $3
               WHERE id = $1"#,
        )
        .bind(schedule.id)
        .bind(next)
        .bind(&error)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        ran += 1;
    }
    Ok(ran)
}

/// Checks for due report schedules once a minute.
pub fn spawn_scheduler(pool: PgPool) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            match run_due(&pool).await {
                Ok(0) => {}
                Ok(n) => tracing::info!("Took {n} scheduled report(s)"),
                Err(e) => tracing::error!("Report scheduler pass failed: {e:?}"),
            }
        }
    });
}
