//! File attachments on records: list, upload, download and remove.
//!
//! Files belong to one revision. Like the record's values, they can only be
//! added or removed while that revision is a Draft; a new revision starts with
//! the previous revision's files. Every upload and removal writes an audit row
//! and an outbox event in the same transaction as the change.
//!
//! Downloads always come back as `attachment` with `nosniff` and a sandboxing
//! CSP, so even a file that slipped past the type check can't run in the app's
//! origin. The browser previews files from a blob it fetched, not by URL.

use axum::{
    body::Body,
    extract::{Multipart, Path, State},
    http::{header, HeaderValue, StatusCode},
    response::Response,
    Json,
};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::Actor;
use crate::attachments::{
    self as files, Attachment, ATTACHMENT_COLUMNS, MAX_ATTACHMENTS_PER_RECORD,
};
use crate::audit::{insert_audit, insert_outbox};
use crate::error::{AppError, AppResult};
use crate::routes::items::crud::check_editable;
use crate::routes::items::hydrate::load_item_for_update;

async fn ensure_item_exists(pool: &PgPool, id: Uuid) -> AppResult<()> {
    let found: Option<Uuid> = sqlx::query_scalar("SELECT id FROM items WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    found
        .map(|_| ())
        .ok_or_else(|| AppError::NotFound("Record not found".to_string()))
}

/// `GET /api/items/{id}/attachments`: this revision's files, oldest first.
pub async fn list_attachments(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Vec<Attachment>>> {
    ensure_item_exists(&pool, id).await?;
    let rows = sqlx::query_as::<_, Attachment>(&format!(
        "SELECT {ATTACHMENT_COLUMNS} FROM attachments WHERE item_id = $1 \
         ORDER BY position, uploaded_at, id"
    ))
    .bind(id)
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

/// Reads the single `file` part, refusing anything over the size limit.
async fn read_file(mut multipart: Multipart) -> AppResult<(String, Vec<u8>)> {
    let read_error = |e: axum::extract::multipart::MultipartError| {
        if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            files::too_large()
        } else {
            AppError::BadRequest(format!("Could not read the upload: {}", e.body_text()))
        }
    };
    while let Some(mut field) = multipart.next_field().await.map_err(read_error)? {
        if field.name() != Some("file") {
            continue;
        }
        let filename = field.file_name().unwrap_or_default().to_string();
        let mut bytes = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(read_error)? {
            if bytes.len() + chunk.len() > files::MAX_ATTACHMENT_BYTES {
                return Err(files::too_large());
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok((filename, bytes));
    }
    Err(AppError::BadRequest(
        "Attach the file as 'file'".to_string(),
    ))
}

/// `POST /api/items/{id}/attachments` (multipart `file`): adds a file to a Draft.
pub async fn upload_attachment(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
    multipart: Multipart,
) -> AppResult<Json<Attachment>> {
    let (raw_name, bytes) = read_file(multipart).await?;
    let filename = files::clean_filename(&raw_name)?;
    let kind = files::classify(&filename, &bytes)?;
    let sha256 = files::sha256_hex(&bytes);

    let mut tx = pool.begin().await?;
    // The row lock orders this upload with submit/release on the same record
    let item = load_item_for_update(&mut tx, id).await?;
    crate::windchill::ensure_writable_id(&mut tx, item.item_type_id).await?;
    check_editable(&item)?;

    let (count, next_position): (i64, i32) = sqlx::query_as(
        "SELECT count(*), COALESCE(max(position) + 1, 0) FROM attachments WHERE item_id = $1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if count >= MAX_ATTACHMENTS_PER_RECORD {
        return Err(AppError::Conflict(format!(
            "{} {} already has {} files, the most one record can hold",
            item.item_code, item.revision, MAX_ATTACHMENTS_PER_RECORD
        )));
    }

    let blob_id = files::store_blob(&mut tx, &sha256, &bytes).await?;
    let now = chrono::Utc::now();
    let attachment_id = Uuid::now_v7();
    let attachment = sqlx::query_as::<_, Attachment>(&format!(
        r#"INSERT INTO attachments (id, item_id, blob_id, filename, content_type, preview,
                                    size_bytes, sha256, uploaded_by, uploaded_by_id,
                                    uploaded_at, position)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
           RETURNING {ATTACHMENT_COLUMNS}"#
    ))
    .bind(attachment_id)
    .bind(id)
    .bind(blob_id)
    .bind(&filename)
    .bind(kind.content_type)
    .bind(kind.preview.as_str())
    .bind(bytes.len() as i64)
    .bind(&sha256)
    .bind(&actor.name)
    .bind(actor.user_ref())
    .bind(now)
    .bind(next_position)
    .fetch_one(&mut *tx)
    .await?;

    let summary = json!({
        "attachment_id": attachment_id,
        "filename": filename,
        "size_bytes": bytes.len(),
        "sha256": sha256,
    });
    insert_audit(
        &mut tx,
        &actor,
        id,
        "ATTACH",
        Some("attachments"),
        None,
        Some(summary.clone()),
        now,
    )
    .await?;
    insert_outbox(&mut tx, "item", id, "ATTACHMENT_ADDED", summary).await?;
    tx.commit().await?;
    Ok(Json(attachment))
}

/// `GET /api/attachments/{id}/content`: the file's bytes, always as a download.
pub async fn download_attachment(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    let row: Option<(String, String, String, Vec<u8>)> = sqlx::query_as(
        r#"SELECT a.filename, a.content_type, a.sha256, b.content
           FROM attachments a JOIN attachment_blobs b ON b.id = a.blob_id
           WHERE a.id = $1"#,
    )
    .bind(id)
    .fetch_optional(&pool)
    .await?;
    let (filename, content_type, sha256, content) =
        row.ok_or_else(|| AppError::NotFound("File not found".to_string()))?;

    let header_value =
        |v: &str| HeaderValue::from_str(v).map_err(|e| AppError::Internal(anyhow::anyhow!(e)));
    let mut response = Response::new(Body::from(content));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, header_value(&content_type)?);
    headers.insert(
        header::CONTENT_DISPOSITION,
        header_value(&files::content_disposition(&filename))?,
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    headers.insert(header::ETAG, header_value(&format!("\"{sha256}\""))?);
    Ok(response)
}

/// `DELETE /api/attachments/{id}`: removes a file from a Draft.
pub async fn delete_attachment(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    actor: Actor,
) -> AppResult<StatusCode> {
    let item_id: Option<Uuid> = sqlx::query_scalar("SELECT item_id FROM attachments WHERE id = $1")
        .bind(id)
        .fetch_optional(&pool)
        .await?;
    let item_id = item_id.ok_or_else(|| AppError::NotFound("File not found".to_string()))?;

    let mut tx = pool.begin().await?;
    let item = load_item_for_update(&mut tx, item_id).await?;
    crate::windchill::ensure_writable_id(&mut tx, item.item_type_id).await?;
    check_editable(&item)?;

    let removed: Option<(Uuid, String, i64, String)> = sqlx::query_as(
        "DELETE FROM attachments WHERE id = $1 AND item_id = $2 \
         RETURNING blob_id, filename, size_bytes, sha256",
    )
    .bind(id)
    .bind(item_id)
    .fetch_optional(&mut *tx)
    .await?;
    // Gone already (another person removed it while we waited for the lock)
    let (blob_id, filename, size_bytes, sha256) =
        removed.ok_or_else(|| AppError::NotFound("File not found".to_string()))?;
    files::remove_blob_if_unused(&mut tx, blob_id).await?;

    let now = chrono::Utc::now();
    let summary = json!({
        "attachment_id": id,
        "filename": filename,
        "size_bytes": size_bytes,
        "sha256": sha256,
    });
    insert_audit(
        &mut tx,
        &actor,
        item_id,
        "DETACH",
        Some("attachments"),
        Some(summary.clone()),
        None,
        now,
    )
    .await?;
    insert_outbox(&mut tx, "item", item_id, "ATTACHMENT_REMOVED", summary).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
