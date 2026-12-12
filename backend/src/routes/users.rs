use axum::{extract::State, Extension, Json};
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::actor::Actor;
use crate::auth::AuthMode;
use crate::error::AppResult;

/// Everyone who can be named in the app. With Entra sign-in that is people who
/// have signed in at least once; the demo users are hidden because nobody can
/// sign in as them.
pub async fn list_users(
    State(pool): State<PgPool>,
    mode: Option<Extension<AuthMode>>,
) -> AppResult<Json<Vec<Actor>>> {
    let entra = mode.is_some_and(|Extension(m)| m.is_entra());
    let users = sqlx::query_as::<_, Actor>(
        "SELECT id, name, title, role FROM users WHERE NOT $1 OR entra_oid IS NOT NULL ORDER BY name",
    )
    .bind(entra)
    .fetch_all(&pool)
    .await?;
    Ok(Json(users))
}

/// The user this request acts as: the signed-in person, or the demo user picked.
pub async fn me(actor: Actor) -> Json<Actor> {
    Json(actor)
}

/// What the web app needs to start sign-in. Public: it is read before anyone signs in.
pub async fn auth_config(mode: Option<Extension<AuthMode>>) -> Json<Value> {
    match mode.map(|Extension(m)| m) {
        Some(AuthMode::Entra(entra)) => {
            let s = &entra.settings;
            Json(json!({
                "mode": "entra",
                "authority": s.authority,
                "client_id": s.client_id,
                "tenant_id": s.tenant_id,
                "scopes": [s.api_scope],
            }))
        }
        _ => Json(json!({ "mode": "demo" })),
    }
}
