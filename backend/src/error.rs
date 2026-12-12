use axum::{
    http::StatusCode,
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

    /// The record changed since the client loaded it.
    #[error("Edit conflict")]
    EditConflict {
        current: Box<HydratedItem>,
        changed_by: String,
        changed_at: chrono::DateTime<chrono::Utc>,
    },

    #[error("Validation failed")]
    Validation(HashMap<String, String>),

    #[error("Bad request: {0}")]
    BadRequest(String),

    #[error("Internal error: {0}")]
    Internal(#[from] anyhow::Error),

    #[error("Database error: {0}")]
    Database(#[from] sqlx::Error),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, message, details) = match &self {
            AppError::NotFound(msg) => (StatusCode::NOT_FOUND, "NOT_FOUND", msg.clone(), None),
            AppError::Conflict(msg) => (StatusCode::CONFLICT, "CONFLICT", msg.clone(), None),
            AppError::Locked(msg) => (StatusCode::CONFLICT, "RECORD_LOCKED", msg.clone(), None),
            AppError::Forbidden(msg) => (StatusCode::FORBIDDEN, "FORBIDDEN", msg.clone(), None),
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
            AppError::BadRequest(msg) => {
                (StatusCode::BAD_REQUEST, "BAD_REQUEST", msg.clone(), None)
            }
            AppError::Internal(e) => {
                tracing::error!("Internal error: {:?}", e);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "INTERNAL_ERROR",
                    "An internal error occurred".to_string(),
                    None,
                )
            }
            AppError::Database(e) => {
                tracing::error!("Database error: {:?}", e);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "INTERNAL_ERROR",
                    "An internal error occurred".to_string(),
                    None,
                )
            }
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

        (status, Json(body)).into_response()
    }
}

pub type AppResult<T> = Result<T, AppError>;
