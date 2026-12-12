//! The user a request acts as.
//!
//! In `entra` mode (see `auth.rs`) this is the signed-in person, resolved from
//! their access token by the sign-in middleware; `X-Acting-As` is ignored.
//! In `demo` mode it is taken from the `X-Acting-As` header: a missing header
//! means Sam Lee, and an id that is malformed or not a known user is rejected with 400.

use axum::{extract::FromRequestParts, http::request::Parts};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::{AuthMode, SignedIn};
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
    /// The Windchill sync, which writes the read-only Windchill records. It is
    /// not a `users` row: its audit rows have no `changed_by_id`.
    pub fn windchill_sync() -> Actor {
        Actor {
            id: Uuid::nil(),
            name: "Windchill sync".to_string(),
            title: "Service".to_string(),
            role: Role::Engineer,
        }
    }

    /// The `users` row to reference from audit and record rows; none for the sync.
    pub fn user_ref(&self) -> Option<Uuid> {
        (!self.id.is_nil()).then_some(self.id)
    }

    pub async fn load(pool: &PgPool, id: Uuid) -> Result<Option<Actor>, AppError> {
        Ok(
            sqlx::query_as::<_, Actor>("SELECT id, name, title, role FROM users WHERE id = $1")
                .bind(id)
                .fetch_optional(pool)
                .await?,
        )
    }

    /// Finds or creates the user for a signed-in Entra account and brings their
    /// name, email and role up to date. New users get their role as their title.
    pub async fn upsert_signed_in(
        pool: &PgPool,
        oid: &str,
        name: &str,
        email: Option<&str>,
        role: Role,
    ) -> Result<Actor, AppError> {
        let title = match role {
            Role::Engineer => "Engineer",
            Role::Approver => "Approver",
        };
        // Writes only when something changed (or every 15 minutes, for the
        // last sign-in time), so ordinary requests stay read-only.
        let updated = sqlx::query_as::<_, Actor>(
            r#"
            INSERT INTO users (id, name, title, role, entra_oid, email, last_sign_in_at)
            VALUES ($1, $2, $3, $4, $5, $6, now())
            ON CONFLICT (entra_oid) DO UPDATE
               SET name = EXCLUDED.name, role = EXCLUDED.role,
                   email = EXCLUDED.email, last_sign_in_at = now()
             WHERE (users.name, users.role, users.email)
                       IS DISTINCT FROM (EXCLUDED.name, EXCLUDED.role, EXCLUDED.email)
                OR users.last_sign_in_at IS NULL
                OR users.last_sign_in_at < now() - interval '15 minutes'
            RETURNING id, name, title, role
            "#,
        )
        .bind(Uuid::now_v7())
        .bind(name)
        .bind(title)
        .bind(role)
        .bind(oid)
        .bind(email)
        .fetch_optional(pool)
        .await?;
        if let Some(actor) = updated {
            return Ok(actor);
        }
        Ok(sqlx::query_as::<_, Actor>(
            "SELECT id, name, title, role FROM users WHERE entra_oid = $1",
        )
        .bind(oid)
        .fetch_one(pool)
        .await?)
    }
}

impl FromRequestParts<PgPool> for Actor {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, pool: &PgPool) -> Result<Self, Self::Rejection> {
        if let Some(SignedIn(actor)) = parts.extensions.get::<SignedIn>() {
            return Ok(actor.clone());
        }
        // Defence in depth: the middleware already refused unsigned requests.
        if parts
            .extensions
            .get::<AuthMode>()
            .is_some_and(AuthMode::is_entra)
        {
            return Err(AppError::Unauthorized("Sign in to continue.".into()));
        }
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
