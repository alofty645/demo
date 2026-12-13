//! Sync runs: re-read every mirrored Windchill object and bring its record up
//! to date. Runs on a schedule (`WINDCHILL_SYNC_MINUTES`) and on "Sync now".
//!
//! One run at a time, across API processes, through a lease row that expires
//! if a process dies mid-run. Each object is written in its own transaction,
//! so one bad object never undoes the others.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use super::{mirror, pulls, table_for_kind, ObjectKind, WindchillClient};
use crate::actor::Actor;
use crate::error::AppResult;

/// A lease outlives a run by at most this long after its last progress.
const LEASE_MINUTES: i32 = 15;
/// How many changed or missing numbers a run keeps for the status panel.
const DETAIL_CAP: usize = 50;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct SyncRun {
    pub id: Uuid,
    pub trigger: String,
    pub started_by: String,
    pub started_at: chrono::DateTime<Utc>,
    pub finished_at: Option<chrono::DateTime<Utc>>,
    pub status: String,
    pub checked: i32,
    pub changed: i32,
    pub flagged_links: i32,
    pub missing: i32,
    pub errors: i32,
    pub message: Option<String>,
    pub details: Value,
    /// Objects a scheduled pull copied in for the first time
    pub added: i32,
}

const RUN_COLUMNS: &str = "id, trigger, started_by, started_at, finished_at, status, checked, \
     changed, flagged_links, missing, errors, message, details, added";

/// Takes the lease and records a new run, or `None` if a run is in progress.
pub async fn start_run(
    pool: &PgPool,
    trigger: &str,
    by: Option<&Actor>,
) -> AppResult<Option<Uuid>> {
    let run_id = Uuid::now_v7();
    let mut tx = pool.begin().await?;
    let took: Option<i32> = sqlx::query_scalar(
        r#"UPDATE windchill_sync_lease
           SET run_id = $1, held_until = now() + make_interval(mins => $2)
           WHERE id = 1 AND (held_until IS NULL OR held_until < now())
           RETURNING id"#,
    )
    .bind(run_id)
    .bind(LEASE_MINUTES)
    .fetch_optional(&mut *tx)
    .await?;
    if took.is_none() {
        return Ok(None);
    }
    // A run whose process died never finished; close it so it doesn't read as running
    sqlx::query(
        r#"UPDATE windchill_sync_runs SET status = 'failed', finished_at = now(),
                  message = 'Stopped before it finished (the API restarted)'
           WHERE status = 'running'"#,
    )
    .execute(&mut *tx)
    .await?;
    let sync = Actor::windchill_sync();
    let by = by.unwrap_or(&sync);
    sqlx::query(
        "INSERT INTO windchill_sync_runs (id, trigger, started_by, started_by_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(run_id)
    .bind(trigger)
    .bind(&by.name)
    .bind(by.user_ref())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(run_id))
}

#[derive(Default)]
struct Tally {
    checked: i32,
    added: i32,
    changed: i32,
    flagged_links: i32,
    missing: i32,
    errors: i32,
    changed_list: Vec<Value>,
    missing_list: Vec<Value>,
    last_error: Option<String>,
}

/// Does the run `start_run` began, then finishes its row and frees the lease.
/// Never fails: problems are recorded on the run.
pub async fn execute_run(pool: &PgPool, wc: &WindchillClient, run_id: Uuid) {
    let mut tally = Tally::default();
    let mut fatal: Option<String> = None;
    if let Err(e) = sync_all(pool, wc, run_id, &mut tally, &mut fatal).await {
        tracing::error!("Windchill sync {run_id} failed: {e:?}");
        fatal = Some("The sync stopped because of an internal error; see the API log".into());
    }
    let status = match (&fatal, tally.errors) {
        (Some(_), _) => "failed",
        (None, 0) => "ok",
        (None, _) => "partial",
    };
    let message = fatal.or_else(|| {
        tally.last_error.as_ref().map(|e| {
            format!(
                "{} object(s) could not be read. Last error: {e}",
                tally.errors
            )
        })
    });
    let details = json!({ "changed": tally.changed_list, "missing": tally.missing_list });
    let finished = sqlx::query(
        r#"UPDATE windchill_sync_runs
           SET finished_at = now(), status = $2, checked = $3, changed = $4, flagged_links = $5,
               missing = $6, errors = $7, message = $8, details = $9, added = $10
           WHERE id = $1"#,
    )
    .bind(run_id)
    .bind(status)
    .bind(tally.checked)
    .bind(tally.changed)
    .bind(tally.flagged_links)
    .bind(tally.missing)
    .bind(tally.errors)
    .bind(&message)
    .bind(&details)
    .bind(tally.added)
    .execute(pool)
    .await;
    let released = sqlx::query(
        "UPDATE windchill_sync_lease SET run_id = NULL, held_until = NULL WHERE id = 1 AND run_id = $1",
    )
    .bind(run_id)
    .execute(pool)
    .await;
    if let Err(e) = finished.and(released) {
        tracing::error!("Could not record the end of Windchill sync {run_id}: {e}");
    }
    tracing::info!(
        "Windchill sync {run_id} {status}: {} checked, {} added, {} changed, {} links flagged, {} missing, {} errors",
        tally.checked,
        tally.added,
        tally.changed,
        tally.flagged_links,
        tally.missing,
        tally.errors
    );
}

async fn sync_all(
    pool: &PgPool,
    wc: &WindchillClient,
    run_id: Uuid,
    tally: &mut Tally,
    fatal: &mut Option<String>,
) -> AppResult<()> {
    // Numbers this run has already read, so a pull doesn't read them again
    let mut refreshed: HashSet<(ObjectKind, String)> = HashSet::new();
    for kind in ObjectKind::ALL {
        let Some(table) = table_for_kind(pool, kind).await? else {
            continue;
        };
        let records: Vec<String> = sqlx::query_scalar(
            "SELECT item_code FROM items WHERE item_type_id = $1 AND is_latest ORDER BY item_code",
        )
        .bind(table.id)
        .fetch_all(pool)
        .await?;
        for number in records {
            tally.checked += 1;
            refreshed.insert((kind, number.clone()));
            match wc.get_by_number(kind, &number).await {
                Ok(Some(object)) => {
                    let update = mirror::upsert(pool, wc, table.id, &object, Utc::now()).await?;
                    if !update.changes.is_empty() {
                        tally.changed += 1;
                        tally.flagged_links += update.flagged_links as i32;
                        if tally.changed_list.len() < DETAIL_CAP {
                            tally.changed_list.push(json!({
                                "kind": kind.key(),
                                "number": number,
                                "item_id": update.item_id,
                                "fields": update.changes.iter().map(|(k, before, after)| json!({
                                    "key": k, "from": before, "to": after
                                })).collect::<Vec<_>>(),
                                "flagged_links": update.flagged_links,
                            }));
                        }
                    }
                }
                Ok(None) => {
                    tally.missing += 1;
                    if tally.missing_list.len() < DETAIL_CAP {
                        tally
                            .missing_list
                            .push(json!({ "kind": kind.key(), "number": number }));
                    }
                }
                Err(e) if e.is_fatal() => {
                    tally.errors += 1;
                    *fatal = Some(e.to_string());
                    return Ok(());
                }
                Err(e) => {
                    tally.errors += 1;
                    tally.last_error = Some(e.to_string());
                }
            }
            if tally.checked % 25 == 0 {
                progress(pool, run_id, tally).await?;
            }
        }
    }
    run_pulls(pool, wc, run_id, tally, fatal, &mut refreshed).await
}

/// Each enabled pull: list its set in Windchill and copy in what is new or
/// changed since the last copy. Unchanged objects (same revision, state and
/// last-modified time) cost no further requests.
async fn run_pulls(
    pool: &PgPool,
    wc: &WindchillClient,
    run_id: Uuid,
    tally: &mut Tally,
    fatal: &mut Option<String>,
    refreshed: &mut HashSet<(ObjectKind, String)>,
) -> AppResult<()> {
    for pull in pulls::enabled_pulls(pool).await? {
        let Some(kind) = pull.object_kind() else {
            continue;
        };
        let objects = match wc
            .list_set(kind, &pull.set(), pull.max_objects.max(1) as usize)
            .await
        {
            Ok(objects) => objects,
            Err(e) => {
                tally.errors += 1;
                pulls::record_result(pool, pull.id, 0, 0, Some(&e.to_string())).await?;
                if e.is_fatal() {
                    *fatal = Some(e.to_string());
                    return Ok(());
                }
                tally.last_error = Some(format!("{}: {e}", pull.name));
                continue;
            }
        };
        let table_id = mirror::mirror_table_id(pool, kind).await?;
        // What each object looks like here now
        let have: HashMap<String, Value> = sqlx::query_as::<_, (String, Value)>(
            "SELECT item_code, properties FROM items WHERE item_type_id = $1 AND is_latest",
        )
        .bind(table_id)
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
        let found = objects.len() as i32;
        let mut added = 0;
        for object in objects {
            if !refreshed.insert((kind, object.number.clone())) {
                continue;
            }
            tally.checked += 1;
            if let Some(props) = have.get(&object.number) {
                let same = |key: &str, v: Option<&String>| {
                    props.get(key).and_then(Value::as_str) == v.map(String::as_str)
                };
                if same("wc_revision", Some(&object.revision))
                    && same("state", Some(&object.state))
                    && same("wc_modified", object.last_modified.as_ref())
                {
                    continue;
                }
            }
            let object = wc.with_change_notice(object).await;
            let update = mirror::upsert(pool, wc, table_id, &object, Utc::now()).await?;
            if update.created {
                added += 1;
                tally.added += 1;
            } else if !update.changes.is_empty() {
                tally.changed += 1;
                tally.flagged_links += update.flagged_links as i32;
                if tally.changed_list.len() < DETAIL_CAP {
                    tally.changed_list.push(json!({
                        "kind": kind.key(),
                        "number": object.number,
                        "item_id": update.item_id,
                        "fields": update.changes.iter().map(|(k, before, after)| json!({
                            "key": k, "from": before, "to": after
                        })).collect::<Vec<_>>(),
                        "flagged_links": update.flagged_links,
                    }));
                }
            }
            if tally.checked % 25 == 0 {
                progress(pool, run_id, tally).await?;
            }
        }
        pulls::record_result(pool, pull.id, found, added, None).await?;
    }
    Ok(())
}

/// Saves counts so far and extends the lease while a long run is working.
async fn progress(pool: &PgPool, run_id: Uuid, tally: &Tally) -> AppResult<()> {
    sqlx::query(
        "UPDATE windchill_sync_runs SET checked = $2, changed = $3, flagged_links = $4 WHERE id = $1",
    )
    .bind(run_id)
    .bind(tally.checked)
    .bind(tally.changed)
    .bind(tally.flagged_links)
    .execute(pool)
    .await?;
    sqlx::query(
        "UPDATE windchill_sync_lease SET held_until = now() + make_interval(mins => $2) WHERE id = 1 AND run_id = $1",
    )
    .bind(run_id)
    .bind(LEASE_MINUTES)
    .execute(pool)
    .await?;
    Ok(())
}

/// Starts and finishes a run in the caller's task (scheduler and tests).
/// `None` if another run is in progress.
pub async fn sync_now(
    pool: &PgPool,
    wc: &WindchillClient,
    trigger: &str,
    by: Option<&Actor>,
) -> AppResult<Option<SyncRun>> {
    let Some(run_id) = start_run(pool, trigger, by).await? else {
        return Ok(None);
    };
    execute_run(pool, wc, run_id).await;
    Ok(Some(get_run(pool, run_id).await?))
}

pub async fn get_run(pool: &PgPool, run_id: Uuid) -> AppResult<SyncRun> {
    Ok(sqlx::query_as::<_, SyncRun>(&format!(
        "SELECT {} FROM windchill_sync_runs WHERE id = $1",
        RUN_COLUMNS
    ))
    .bind(run_id)
    .fetch_one(pool)
    .await?)
}

pub async fn recent_runs(pool: &PgPool, limit: i64) -> AppResult<Vec<SyncRun>> {
    Ok(sqlx::query_as::<_, SyncRun>(&format!(
        "SELECT {} FROM windchill_sync_runs ORDER BY started_at DESC, id DESC LIMIT $1",
        RUN_COLUMNS
    ))
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// Runs a sync every `sync_minutes`, first one interval after start.
pub fn spawn_scheduler(pool: PgPool, wc: Arc<WindchillClient>) {
    let minutes = wc.config.sync_minutes;
    if minutes == 0 {
        tracing::info!("Windchill sync runs only when someone clicks Sync now");
        return;
    }
    tracing::info!("Windchill sync every {minutes} minute(s)");
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(minutes * 60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await; // the first tick is immediate
        loop {
            tick.tick().await;
            match sync_now(&pool, &wc, "schedule", None).await {
                Ok(None) => {
                    tracing::info!("Scheduled Windchill sync skipped: one is already running")
                }
                Ok(Some(_)) => {}
                Err(e) => tracing::error!("Scheduled Windchill sync could not start: {e:?}"),
            }
        }
    });
}
