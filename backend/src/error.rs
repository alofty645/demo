use std::any::Any;

use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use std::collections::HashMap;

use crate::models::HydratedItem;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Conflict: {0}")]
    Conflict(String),

    /// The record's lifecycle state (In Review, Released, Obsolete) forbids edits.
    #[error("Locked: {0}")]
    Locked(String),

    #[error("Forbidden: {0}")]
    Forbidden(String),

    /// No valid sign-in (missing, expired or rejected token). Sent with
    /// `WWW-Authenticate: Bearer` so clients know to sign in again.
    #[error("Unauthorized: {0}")]
    Unauthorized(String),

    /// A service the request depends on (the identity provider's keys) is
    /// unreachable right now.
    #[error("Service unavailable: {0}")]
    Unavailable(String),

    /// Windchill (or another system the app reads from) failed or refused.
    /// The message is safe to show: it never carries credentials.
    #[error("Upstream error: {0}")]
    Upstream(String),

    /// The record changed since the client loaded it.
    #[error("Edit conflict")]
    EditConflict {
        current: Box<HydratedItem>,
        changed_by: String,
        changed_at: chrono::DateTime<chrono::Utc>,
    },

    #[error("Validation failed")]
    Validation(HashMap<String, String>),

    /// The upload is bigger than the route allows (413 `PAYLOAD_TOO_LARGE`).
    #[error("Too large: {0}")]
    TooLarge(String),

    #[error("Bad request: {0}")]
    BadRequest(String),

    /// A 409 with its own code (e.g. `DRAFT_REQUIRED`, `DRAFT_OPEN`) and optional details.
    #[error("Conflict {code}: {message}")]
    CodedConflict {
        code: &'static str,
        message: String,
        details: Option<serde_json::Value>,
    },

    /// Too many requests of one kind from one person (429 `RATE_LIMITED`,
    /// sent with `Retry-After`).
    #[error("Rate limited: {message}")]
    RateLimited {
        message: String,
        retry_after_secs: u64,
    },

    #[error("Internal error: {0}")]
    Internal(#[from] anyhow::Error),

    #[error("Database error: {0}")]
    Database(#[from] sqlx::Error),
}

impl AppError {
    /// A 422 for one field: `details` is `{ key: message }`.
    pub fn field(key: impl Into<String>, message: impl Into<String>) -> Self {
        AppError::Validation(HashMap::from([(key.into(), message.into())]))
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, message, details) = match &self {
            AppError::NotFound(msg) => (StatusCode::NOT_FOUND, "NOT_FOUND", msg.clone(), None),
            AppError::Conflict(msg) => (StatusCode::CONFLICT, "CONFLICT", msg.clone(), None),
            AppError::Locked(msg) => (StatusCode::CONFLICT, "RECORD_LOCKED", msg.clone(), None),
            AppError::Forbidden(msg) => (StatusCode::FORBIDDEN, "FORBIDDEN", msg.clone(), None),
            AppError::Unauthorized(msg) => {
                (StatusCode::UNAUTHORIZED, "UNAUTHORIZED", msg.clone(), None)
            }
            AppError::Unavailable(msg) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "SERVICE_UNAVAILABLE",
                msg.clone(),
                None,
            ),
            AppError::Upstream(msg) => (
                StatusCode::BAD_GATEWAY,
                "WINDCHILL_UNAVAILABLE",
                msg.clone(),
                None,
            ),
            AppError::Validation(errors) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "VALIDATION_FAILED",
                "Validation failed".to_string(),
                Some(json!(errors)),
            ),
            AppError::EditConflict {
                current,
                changed_by,
                changed_at,
            } => (
                StatusCode::CONFLICT,
                "EDIT_CONFLICT",
                format!(
                    "{} {} was changed by {} since you loaded it",
                    current.item_code, current.revision, changed_by
                ),
                Some(json!({
                    "current": current,
                    "changed_by": changed_by,
                    "changed_at": changed_at,
                })),
            ),
            AppError::CodedConflict {
                code,
                message,
                details,
            } => (
                StatusCode::CONFLICT,
                *code,
                message.clone(),
                details.clone(),
            ),
            AppError::BadRequest(msg) => {
                (StatusCode::BAD_REQUEST, "BAD_REQUEST", msg.clone(), None)
            }
            AppError::RateLimited { message, .. } => (
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMITED",
                message.clone(),
                None,
            ),
            AppError::TooLarge(msg) => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "PAYLOAD_TOO_LARGE",
                msg.clone(),
                None,
            ),
            AppError::Internal(e) => {
                tracing::error!("Internal error: {:?}", e);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "INTERNAL_ERROR",
                    INTERNAL_MESSAGE.to_string(),
                    None,
                )
            }
            AppError::Database(e) => {
                tracing::error!("Database error: {:?}", e);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "INTERNAL_ERROR",
                    INTERNAL_MESSAGE.to_string(),
                    None,
                )
            }
        };

        let retry_after = match &self {
            AppError::RateLimited {
                retry_after_secs, ..
            } => Some(*retry_after_secs),
            _ => None,
        };
        let body = if let Some(details) = details {
            json!({
                "error": {
                    "code": code,
                    "message": message,
                    "details": details
                }
            })
        } else {
            json!({
                "error": {
                    "code": code,
                    "message": message
                }
            })
        };

        let mut response = (status, Json(body)).into_response();
        if status == StatusCode::UNAUTHORIZED {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if let Some(secs) = retry_after {
            if let Ok(value) = HeaderValue::from_str(&secs.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
        }
        response
    }
}

pub type AppResult<T> = Result<T, AppError>;

/// The only message a client ever sees for a 500. Details go to the server log.
pub const INTERNAL_MESSAGE: &str = "Internal server error";

fn error_body(status: StatusCode, code: &str, message: &str) -> Response {
    let body = json!({ "error": { "code": code, "message": message } });
    (status, Json(body)).into_response()
}

/// Turns a handler panic into a plain 500 without the panic text.
pub fn panic_response(panic: Box<dyn Any + Send + 'static>) -> Response {
    let detail = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("unknown panic");
    tracing::error!("Handler panicked: {detail}");
    error_body(
        StatusCode::INTERNAL_SERVER_ERROR,
        "INTERNAL_ERROR",
        INTERNAL_MESSAGE,
    )
}

/// Gives framework-generated errors (body too large, timeout, panics, extractor
/// rejections for 5xx) the same JSON error shape as `AppError`, and makes sure no
/// plain-text 5xx body from a library reaches the client.
pub async fn envelope_bare_errors(res: Response) -> Response {
    let status = res.status();
    if !(status.is_client_error() || status.is_server_error()) {
        return res;
    }
    let is_json = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    if is_json {
        return res;
    }
    match status {
        StatusCode::PAYLOAD_TOO_LARGE => {
            error_body(status, "PAYLOAD_TOO_LARGE", "Request body is too large")
        }
        StatusCode::REQUEST_TIMEOUT => error_body(
            status,
            "TIMEOUT",
            "The request took too long and was stopped",
        ),
        s if s.is_server_error() => error_body(status, "INTERNAL_ERROR", INTERNAL_MESSAGE),
        _ => res,
    }
}
