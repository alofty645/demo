//! The demo user a request acts as, taken from the `X-Acting-As` header.
//! There is no sign-in in the POC: a missing header means Sam Lee, and an
//! id that is malformed or not a known user is rejected with 400.

use axum::{extract::FromRequestParts, http::request::Parts};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::AppError;

pub const ACTING_AS_HEADER: &str = "x-acting-as";
pub const DEFAULT_ACTOR_ID: Uuid = Uuid::from_u128(0x00000000_0000_7000_8000_000000000001);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[sqlx(type_name = "text")]
pub enum Role {
    Engineer,
    Approver,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Actor {
    pub id: Uuid,
    pub name: String,
    pub title: String,
    pub role: Role,
}

impl Actor {
    pub async fn load(pool: &PgPool, id: Uuid) -> Result<Option<Actor>, AppError> {
        Ok(
            sqlx::query_as::<_, Actor>("SELECT id, name, title, role FROM users WHERE id = $1")
                .bind(id)
                .fetch_optional(pool)
                .await?,
        )
    }
}

impl FromRequestParts<PgPool> for Actor {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, pool: &PgPool) -> Result<Self, Self::Rejection> {
        let id = match parts.headers.get(ACTING_AS_HEADER) {
            None => DEFAULT_ACTOR_ID,
            Some(value) => value
                .to_str()
                .ok()
                .and_then(|s| Uuid::parse_str(s.trim()).ok())
                .ok_or_else(|| AppError::BadRequest("X-Acting-As must be a user id".to_string()))?,
        };
        Actor::load(pool, id)
            .await?
            .ok_or_else(|| AppError::BadRequest(format!("Unknown user {} in X-Acting-As", id)))
    }
}
