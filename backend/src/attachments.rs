//! File attachments: which files are accepted, how they are named and served,
//! and the storage helpers the routes and the revise step share.
//!
//! The server decides a file's type from its extension and then checks that the
//! bytes really are that kind of file. The browser's own Content-Type is never
//! trusted, and nothing that can run script (HTML, SVG, JavaScript) is accepted.

use chrono::{DateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::{AppError, AppResult};

/// Largest file one upload may carry.
pub const MAX_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;

/// Request body limit for the upload route: the file plus multipart framing.
pub const ATTACHMENT_BODY_LIMIT: usize = MAX_ATTACHMENT_BYTES + 64 * 1024;

/// Files one revision of a record can hold.
pub const MAX_ATTACHMENTS_PER_RECORD: i64 = 100;

/// Longest stored file name, in characters.
pub const MAX_FILENAME_CHARS: usize = 200;

/// What the user is told when a file type is refused.
pub const ACCEPTED_TYPES: &str =
    "PDF, images (PNG, JPEG, GIF, WebP), text or CSV, Excel, Word, PowerPoint and STEP files";

/// How the browser can show a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preview {
    Image,
    Pdf,
    Text,
    None,
}

impl Preview {
    pub fn as_str(self) -> &'static str {
        match self {
            Preview::Image => "image",
            Preview::Pdf => "pdf",
            Preview::Text => "text",
            Preview::None => "none",
        }
    }
}

/// An accepted file kind: the type the server serves it as and how to check it.
#[derive(Debug, Clone, Copy)]
pub struct FileKind {
    pub content_type: &'static str,
    pub preview: Preview,
    check: Check,
    label: &'static str,
}

#[derive(Debug, Clone, Copy)]
enum Check {
    Prefix(&'static [&'static [u8]]),
    Webp,
    /// Text: no NUL bytes anywhere.
    Text,
    /// STEP: text starting with the ISO 10303-21 header.
    Step,
}

const ZIP: &[&[u8]] = &[b"PK\x03\x04"];
const OLE: &[&[u8]] = &[b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"];

fn kind_for_extension(ext: &str) -> Option<FileKind> {
    let k = |content_type, preview, check, label| FileKind {
        content_type,
        preview,
        check,
        label,
    };
    Some(match ext {
        "pdf" => k(
            "application/pdf",
            Preview::Pdf,
            Check::Prefix(&[b"%PDF-"]),
            "PDF",
        ),
        "png" => k(
            "image/png",
            Preview::Image,
            Check::Prefix(&[b"\x89PNG\r\n\x1a\n"]),
            "PNG image",
        ),
        "jpg" | "jpeg" => k(
            "image/jpeg",
            Preview::Image,
            Check::Prefix(&[b"\xFF\xD8\xFF"]),
            "JPEG image",
        ),
        "gif" => k(
            "image/gif",
            Preview::Image,
            Check::Prefix(&[b"GIF87a", b"GIF89a"]),
            "GIF image",
        ),
        "webp" => k("image/webp", Preview::Image, Check::Webp, "WebP image"),
        "txt" | "log" => k(
            "text/plain; charset=utf-8",
            Preview::Text,
            Check::Text,
            "text file",
        ),
        "csv" => k(
            "text/csv; charset=utf-8",
            Preview::Text,
            Check::Text,
            "CSV file",
        ),
        "xlsx" => k(
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Preview::None,
            Check::Prefix(ZIP),
            "Excel workbook",
        ),
        "docx" => k(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            Preview::None,
            Check::Prefix(ZIP),
            "Word document",
        ),
        "pptx" => k(
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            Preview::None,
            Check::Prefix(ZIP),
            "PowerPoint file",
        ),
        "xls" => k(
            "application/vnd.ms-excel",
            Preview::None,
            Check::Prefix(OLE),
            "Excel workbook",
        ),
        "doc" => k(
            "application/msword",
            Preview::None,
            Check::Prefix(OLE),
            "Word document",
        ),
        "step" | "stp" => k("model/step", Preview::None, Check::Step, "STEP model"),
        _ => return None,
    })
}

impl FileKind {
    fn matches(&self, bytes: &[u8]) -> bool {
        match self.check {
            Check::Prefix(prefixes) => prefixes.iter().any(|p| bytes.starts_with(p)),
            Check::Webp => bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
            Check::Text => !bytes.contains(&0),
            Check::Step => {
                let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
                let start = body
                    .iter()
                    .position(|b| !b.is_ascii_whitespace())
                    .unwrap_or(body.len());
                body[start..].starts_with(b"ISO-10303-21;") && !bytes.contains(&0)
            }
        }
    }
}

/// The last `.ext` of a name, lower case.
fn extension(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then(|| ext.to_ascii_lowercase())
}

/// A safe display name: no folders, no control or bidi characters, trimmed,
/// at most [`MAX_FILENAME_CHARS`] characters with the extension kept.
pub fn clean_filename(raw: &str) -> AppResult<String> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
                )
        })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').trim().to_string();
    if cleaned.is_empty() {
        return Err(AppError::field("file", "The file needs a name"));
    }
    if cleaned.chars().count() <= MAX_FILENAME_CHARS {
        return Ok(cleaned);
    }
    // Shorten the stem, keep the extension
    let ext = cleaned
        .rsplit_once('.')
        .map(|(_, e)| format!(".{e}"))
        .filter(|e| e.chars().count() <= 16)
        .unwrap_or_default();
    let keep = MAX_FILENAME_CHARS - ext.chars().count();
    let stem: String = cleaned
        .chars()
        .take(cleaned.chars().count() - ext.chars().count())
        .take(keep)
        .collect();
    Ok(format!("{}{}", stem.trim_end(), ext))
}

/// Checks an upload and works out how to store and serve it.
pub fn classify(filename: &str, bytes: &[u8]) -> AppResult<FileKind> {
    if bytes.is_empty() {
        return Err(AppError::field("file", "The file is empty"));
    }
    if bytes.len() > MAX_ATTACHMENT_BYTES {
        return Err(too_large());
    }
    let kind = extension(filename)
        .and_then(|ext| kind_for_extension(&ext))
        .ok_or_else(|| {
            AppError::field(
                "file",
                format!("This file type can't be attached. Attach {ACCEPTED_TYPES}."),
            )
        })?;
    if !kind.matches(bytes) {
        return Err(AppError::field(
            "file",
            format!(
                "{filename} doesn't look like a real {}. Check it opens, then attach it again.",
                kind.label
            ),
        ));
    }
    Ok(kind)
}

pub fn too_large() -> AppError {
    AppError::TooLarge(format!(
        "Files can be up to {} MB",
        MAX_ATTACHMENT_BYTES / (1024 * 1024)
    ))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `Content-Disposition` that always downloads, with the name in both the
/// plain (ASCII fallback) and RFC 5987 (UTF-8) forms.
pub fn content_disposition(filename: &str) -> String {
    let fallback: String = filename
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for b in filename.as_bytes() {
        let c = *b as char;
        if c.is_ascii_alphanumeric() || "!#$&+-.^_`|~".contains(c) {
            encoded.push(c);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
}

/// One file on one revision, as the API returns it.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Attachment {
    pub id: Uuid,
    pub item_id: Uuid,
    pub filename: String,
    pub content_type: String,
    pub preview: String,
    pub size_bytes: i64,
    pub sha256: String,
    pub uploaded_by: String,
    pub uploaded_by_id: Option<Uuid>,
    pub uploaded_at: DateTime<Utc>,
}

pub const ATTACHMENT_COLUMNS: &str = "id, item_id, filename, content_type, preview, size_bytes, \
     sha256, uploaded_by, uploaded_by_id, uploaded_at";

/// Stores the bytes once per distinct file and returns the blob id. The
/// returned blob row is key-share locked, so it can't be cleaned up before
/// the caller's attachment row commits.
pub async fn store_blob(conn: &mut PgConnection, sha256: &str, bytes: &[u8]) -> AppResult<Uuid> {
    for _ in 0..3 {
        let inserted: Option<Uuid> = sqlx::query_scalar(
            r#"INSERT INTO attachment_blobs (id, sha256, size_bytes, content)
               VALUES ($1, $2, $3, $4)
               ON CONFLICT (sha256) DO NOTHING
               RETURNING id"#,
        )
        .bind(Uuid::now_v7())
        .bind(sha256)
        .bind(bytes.len() as i64)
        .bind(bytes)
        .fetch_optional(&mut *conn)
        .await?;
        if let Some(id) = inserted {
            return Ok(id);
        }
        let existing: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM attachment_blobs WHERE sha256 = $1 FOR KEY SHARE")
                .bind(sha256)
                .fetch_optional(&mut *conn)
                .await?;
        if let Some(id) = existing {
            return Ok(id);
        }
        // Removed by a concurrent clean-up between the two statements: try again
    }
    Err(AppError::Conflict(
        "The file could not be saved right now; try again".to_string(),
    ))
}

/// Deletes a blob nothing refers to any more. Runs in a savepoint so a
/// concurrent upload of the same file (which keeps the blob) never fails the
/// caller's transaction.
pub async fn remove_blob_if_unused(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    blob_id: Uuid,
) -> AppResult<()> {
    let mut savepoint = sqlx::Acquire::begin(&mut **tx).await?;
    let result = sqlx::query(
        r#"DELETE FROM attachment_blobs b
           WHERE b.id = $1 AND NOT EXISTS (SELECT 1 FROM attachments a WHERE a.blob_id = b.id)"#,
    )
    .bind(blob_id)
    .execute(&mut *savepoint)
    .await;
    match result {
        Ok(_) => savepoint.commit().await?,
        Err(e) => {
            tracing::info!("kept attachment blob {blob_id}: {e}");
            savepoint.rollback().await?;
        }
    }
    Ok(())
}

/// Gives a new revision the same files as the one it came from (same blobs).
pub async fn copy_to_revision(
    conn: &mut PgConnection,
    from_item: Uuid,
    to_item: Uuid,
) -> AppResult<usize> {
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM attachments WHERE item_id = $1 ORDER BY position, id")
            .bind(from_item)
            .fetch_all(&mut *conn)
            .await?;
    for old_id in &ids {
        sqlx::query(
            r#"INSERT INTO attachments (id, item_id, blob_id, filename, content_type, preview,
                                        size_bytes, sha256, uploaded_by, uploaded_by_id,
                                        uploaded_at, position)
               SELECT $1, $2, blob_id, filename, content_type, preview, size_bytes, sha256,
                      uploaded_by, uploaded_by_id, uploaded_at, position
               FROM attachments WHERE id = $3"#,
        )
        .bind(Uuid::now_v7())
        .bind(to_item)
        .bind(old_id)
        .execute(&mut *conn)
        .await?;
    }
    Ok(ids.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_contents_against_extension() {
        assert!(classify("report.pdf", b"%PDF-1.7 ...").is_ok());
        assert!(classify("report.PDF", b"%PDF-1.4").is_ok());
        assert!(classify("photo.png", b"<html><script>").is_err());
        assert!(classify("page.html", b"<html>").is_err());
        assert!(classify("logo.svg", b"<svg/>").is_err());
        assert!(classify("noext", b"%PDF-").is_err());
        assert!(classify(".pdf", b"%PDF-").is_err());
        assert!(classify("notes.txt", b"plain text").is_ok());
        assert!(classify("notes.txt", b"bin\0ary").is_err());
        assert!(classify("model.stp", b"\xEF\xBB\xBF\nISO-10303-21;\nHEADER;").is_ok());
        assert!(classify("model.step", b"HEADER;").is_err());
        assert!(classify("pic.webp", b"RIFF\0\0\0\0WEBPVP8 ").is_ok());
        assert!(classify("empty.pdf", b"").is_err());
    }

    #[test]
    fn cleans_names() {
        assert_eq!(
            clean_filename("C:\\Users\\x\\cert.pdf").unwrap(),
            "cert.pdf"
        );
        assert_eq!(clean_filename("../../etc/passwd").unwrap(), "passwd");
        assert_eq!(
            clean_filename("a\u{202E}fdp.exe\u{0007}.pdf").unwrap(),
            "afdp.exe.pdf"
        );
        assert!(clean_filename("   ").is_err());
        let long = format!("{}.pdf", "x".repeat(300));
        let cleaned = clean_filename(&long).unwrap();
        assert_eq!(cleaned.chars().count(), MAX_FILENAME_CHARS);
        assert!(cleaned.ends_with(".pdf"));
    }

    #[test]
    fn disposition_is_safe() {
        assert_eq!(
            content_disposition("Prüfbericht \"A\".pdf"),
            "attachment; filename=\"Pr_fbericht _A_.pdf\"; filename*=UTF-8''Pr%C3%BCfbericht%20%22A%22.pdf"
        );
    }
}
