//! Sign-in. Two modes, chosen by `AUTH_MODE`:
//!
//! * `demo` (default): no sign-in. The `X-Acting-As` header picks a demo user
//!   (see `actor.rs`). This is what the POC has always done.
//! * `entra`: Microsoft Entra ID (Azure AD). The web app signs people in with
//!   the authorization code flow and PKCE and sends the access token as
//!   `Authorization: Bearer`. Every `/api` route except the public ones below
//!   checks the token's signature against Entra's published keys, its issuer,
//!   audience, expiry, tenant and scope, then maps the person to a `users` row
//!   by their Entra object id (created on first sign-in). The role comes from
//!   the token's app roles on every request, so IT stays the source of truth.
//!   `X-Acting-As` is ignored.
//!
//! IT's setup steps and the settings they hand back are in `docs/entra-id-setup.md`.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    extract::{Request, State},
    http::{header, HeaderMap},
    middleware::Next,
    response::{IntoResponse, Response},
};
use jsonwebtoken::{decode, decode_header, jwk::Jwk, Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgPool;
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

use crate::actor::{Actor, Role};
use crate::error::AppError;

/// Routes anyone may call in `entra` mode: the health check, and the settings
/// the web app needs before it can sign anyone in.
pub const PUBLIC_PATHS: &[&str] = &["/api/health", "/api/auth/config"];

/// Signing keys are fetched again at least this often (Entra rotates them).
const KEY_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// A token with an unknown key id triggers a refetch, but no more than this often.
const MIN_REFETCH_GAP: Duration = Duration::from_secs(60);
/// Clock skew allowed on `exp` / `nbf`.
const LEEWAY_SECS: u64 = 120;

const DEFAULT_APPROVER_ROLE: &str = "PLM.Approver";
const DEFAULT_ENGINEER_ROLE: &str = "PLM.Engineer";
const DEFAULT_SCOPE_NAME: &str = "access_as_user";
const MICROSOFT_LOGIN: &str = "https://login.microsoftonline.com";

/// Which sign-in the API enforces. Added to every request's extensions by
/// [`require_sign_in`], so extractors and handlers can ask.
#[derive(Clone)]
pub enum AuthMode {
    Demo,
    Entra(Arc<EntraAuth>),
}

impl AuthMode {
    /// Reads `AUTH_MODE` (`demo` or `entra`, default `demo`) and, for `entra`,
    /// the `ENTRA_*` settings. A bad or missing setting is a startup error,
    /// never a silent fallback to demo mode.
    pub fn from_env() -> anyhow::Result<Self> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let mode = get("AUTH_MODE")
            .map(|m| m.trim().to_ascii_lowercase())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "demo".to_string());
        match mode.as_str() {
            "demo" => Ok(AuthMode::Demo),
            "entra" => Ok(AuthMode::Entra(Arc::new(EntraAuth::new(
                EntraSettings::from_lookup(get)?,
            )?))),
            other => anyhow::bail!("AUTH_MODE must be `demo` or `entra`, not `{other}`"),
        }
    }

    pub fn is_entra(&self) -> bool {
        matches!(self, AuthMode::Entra(_))
    }

    pub fn name(&self) -> &'static str {
        match self {
            AuthMode::Demo => "demo",
            AuthMode::Entra(_) => "entra",
        }
    }
}

/// The values IT hands back after registering the app (see the setup guide).
#[derive(Debug, Clone)]
pub struct EntraSettings {
    /// Directory (tenant) ID.
    pub tenant_id: String,
    /// Application (client) ID of the app registration.
    pub client_id: String,
    /// Token issuer, `https://login.microsoftonline.com/{tenant}/v2.0` unless
    /// overridden (only a local mock provider needs to).
    pub authority: String,
    /// Full scope the web app asks for, `api://{client}/access_as_user` by default.
    pub api_scope: String,
    pub approver_role: String,
    pub engineer_role: String,
}

impl EntraSettings {
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let value = |key: &str| {
            get(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let required = |key: &str| {
            value(key).ok_or_else(|| {
                anyhow::anyhow!("AUTH_MODE=entra needs {key} (see docs/entra-id-setup.md)")
            })
        };

        let tenant_id = required("ENTRA_TENANT_ID")?.to_ascii_lowercase();
        let client_id = required("ENTRA_CLIENT_ID")?.to_ascii_lowercase();
        if Uuid::parse_str(&tenant_id).is_err() {
            anyhow::bail!("ENTRA_TENANT_ID must be the Directory (tenant) ID, a GUID");
        }
        if Uuid::parse_str(&client_id).is_err() {
            anyhow::bail!("ENTRA_CLIENT_ID must be the Application (client) ID, a GUID");
        }

        let authority = value("ENTRA_AUTHORITY")
            .unwrap_or_else(|| format!("{MICROSOFT_LOGIN}/{tenant_id}/v2.0"))
            .trim_end_matches('/')
            .to_string();
        if !(authority.starts_with("https://") || is_local_http(&authority)) {
            anyhow::bail!("ENTRA_AUTHORITY must be an https:// URL");
        }

        let api_scope = value("ENTRA_API_SCOPE")
            .unwrap_or_else(|| format!("api://{client_id}/{DEFAULT_SCOPE_NAME}"));
        if !api_scope.contains('/') {
            anyhow::bail!(
                "ENTRA_API_SCOPE must be a full scope such as api://<client id>/access_as_user"
            );
        }

        Ok(EntraSettings {
            tenant_id,
            client_id,
            authority,
            api_scope,
            approver_role: value("ENTRA_APPROVER_ROLE").unwrap_or(DEFAULT_APPROVER_ROLE.into()),
            engineer_role: value("ENTRA_ENGINEER_ROLE").unwrap_or(DEFAULT_ENGINEER_ROLE.into()),
        })
    }

    /// Issuers a token may carry: the authority (v2 tokens) and, for Microsoft's
    /// own authority, the v1 form in case the app is left on v1 access tokens.
    fn issuers(&self) -> Vec<String> {
        let mut issuers = vec![self.authority.clone()];
        if self.authority.starts_with(MICROSOFT_LOGIN) {
            issuers.push(format!("https://sts.windows.net/{}/", self.tenant_id));
        }
        issuers
    }

    /// Audiences a token may carry: the client id (v2) or the Application ID URI (v1).
    fn audiences(&self) -> Vec<String> {
        let mut audiences = vec![self.client_id.clone()];
        if let Some((uri, _)) = self.api_scope.rsplit_once('/') {
            audiences.push(uri.to_string());
        }
        audiences
    }

    /// The scope's own name (`access_as_user`), which must be in the token's `scp`.
    /// ID tokens have no `scp`, so this also stops an ID token being used as an access token.
    fn scope_name(&self) -> &str {
        self.api_scope.rsplit('/').next().unwrap_or(&self.api_scope)
    }

    fn metadata_url(&self) -> String {
        format!("{}/.well-known/openid-configuration", self.authority)
    }
}

/// Plain http is accepted only for a provider on this machine (a local mock).
fn is_local_http(url: &str) -> bool {
    // Compare the parsed host exactly: a prefix check would also accept
    // `http://localhost.example.com`.
    url::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "http"
            && match u.host() {
                Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
                Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
                Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                None => false,
            }
    })
}

/// The claims this app reads from an Entra access token.
#[derive(Debug, Deserialize)]
pub struct EntraClaims {
    pub oid: Option<String>,
    pub tid: Option<String>,
    pub name: Option<String>,
    pub preferred_username: Option<String>,
    pub email: Option<String>,
    pub upn: Option<String>,
    #[serde(default)]
    pub roles: Vec<String>,
    pub scp: Option<String>,
}

#[derive(Debug)]
pub enum TokenError {
    /// The token is malformed, forged, expired or meant for something else.
    Invalid(String),
    /// Entra's signing keys could not be fetched.
    KeysUnavailable(String),
}

impl From<TokenError> for AppError {
    fn from(e: TokenError) -> Self {
        match e {
            TokenError::Invalid(reason) => {
                tracing::info!("Rejected access token: {reason}");
                AppError::Unauthorized(
                    "Your sign-in is not valid or has expired. Sign in again.".into(),
                )
            }
            TokenError::KeysUnavailable(reason) => {
                tracing::error!("Cannot fetch Entra signing keys: {reason}");
                AppError::Unavailable(
                    "Cannot reach Microsoft sign-in to check your token. Try again shortly.".into(),
                )
            }
        }
    }
}

#[derive(Default)]
struct KeyCache {
    keys: HashMap<String, DecodingKey>,
    fetched_at: Option<Instant>,
}

/// Token checking for `entra` mode, with Entra's signing keys cached in memory.
pub struct EntraAuth {
    pub settings: EntraSettings,
    http: reqwest::Client,
    cache: RwLock<KeyCache>,
    refetch: Mutex<()>,
    min_refetch_gap: Duration,
}

impl EntraAuth {
    pub fn new(settings: EntraSettings) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(EntraAuth {
            settings,
            http,
            cache: RwLock::new(KeyCache::default()),
            refetch: Mutex::new(()),
            min_refetch_gap: MIN_REFETCH_GAP,
        })
    }

    /// Changes how soon an unknown key id may trigger another key fetch (tests).
    pub fn with_min_refetch_gap(mut self, gap: Duration) -> Self {
        self.min_refetch_gap = gap;
        self
    }

    /// Checks an access token and returns its claims.
    pub async fn verify(&self, token: &str) -> Result<EntraClaims, TokenError> {
        let header = decode_header(token).map_err(|e| TokenError::Invalid(e.to_string()))?;
        if header.alg != Algorithm::RS256 {
            return Err(TokenError::Invalid(format!("algorithm {:?}", header.alg)));
        }
        let kid = header
            .kid
            .ok_or_else(|| TokenError::Invalid("no key id".into()))?;
        let key = self.key(&kid).await?;

        let s = &self.settings;
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_issuer(&s.issuers());
        validation.set_audience(&s.audiences());
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);
        validation.validate_nbf = true;
        validation.leeway = LEEWAY_SECS;

        let claims = decode::<EntraClaims>(token, &key, &validation)
            .map_err(|e| TokenError::Invalid(e.to_string()))?
            .claims;

        if !claims
            .tid
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case(&s.tenant_id))
        {
            return Err(TokenError::Invalid("wrong tenant".into()));
        }
        let scope = s.scope_name();
        if !claims
            .scp
            .as_deref()
            .is_some_and(|scp| scp.split(' ').any(|x| x == scope))
        {
            return Err(TokenError::Invalid(format!("no `{scope}` scope")));
        }
        if claims.oid.as_deref().is_none_or(str::is_empty) {
            return Err(TokenError::Invalid("no object id".into()));
        }
        Ok(claims)
    }

    /// The PLM role for a token's app roles; Approver wins if both are assigned.
    pub fn role_for(&self, roles: &[String]) -> Option<Role> {
        let has = |name: &str| roles.iter().any(|r| r.eq_ignore_ascii_case(name));
        if has(&self.settings.approver_role) {
            Some(Role::Approver)
        } else if has(&self.settings.engineer_role) {
            Some(Role::Engineer)
        } else {
            None
        }
    }

    async fn key(&self, kid: &str) -> Result<DecodingKey, TokenError> {
        {
            let cache = self.cache.read().await;
            if is_fresh(&cache) {
                if let Some(key) = cache.keys.get(kid) {
                    return Ok(key.clone());
                }
            }
        }

        // One refetch at a time; others wait and then read what it found.
        let _guard = self.refetch.lock().await;
        {
            let cache = self.cache.read().await;
            if is_fresh(&cache) {
                if let Some(key) = cache.keys.get(kid) {
                    return Ok(key.clone());
                }
                let recently = cache
                    .fetched_at
                    .is_some_and(|t| t.elapsed() < self.min_refetch_gap);
                if recently {
                    return Err(TokenError::Invalid(format!("unknown key id {kid}")));
                }
            }
        }

        match self.fetch_keys().await {
            Ok(keys) => {
                let mut cache = self.cache.write().await;
                cache.keys = keys;
                cache.fetched_at = Some(Instant::now());
                cache
                    .keys
                    .get(kid)
                    .cloned()
                    .ok_or_else(|| TokenError::Invalid(format!("unknown key id {kid}")))
            }
            Err(e) => {
                // Keep serving with the keys we had if Entra is briefly unreachable.
                let cache = self.cache.read().await;
                cache.keys.get(kid).cloned().ok_or(e)
            }
        }
    }

    async fn fetch_keys(&self) -> Result<HashMap<String, DecodingKey>, TokenError> {
        let unavailable = |e: reqwest::Error| TokenError::KeysUnavailable(e.to_string());
        let metadata: Value = self
            .http
            .get(self.settings.metadata_url())
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(unavailable)?
            .json()
            .await
            .map_err(unavailable)?;
        let jwks_uri = metadata["jwks_uri"].as_str().ok_or_else(|| {
            TokenError::KeysUnavailable("discovery document has no jwks_uri".into())
        })?;
        let jwks: Value = self
            .http
            .get(jwks_uri)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(unavailable)?
            .json()
            .await
            .map_err(unavailable)?;

        let mut keys = HashMap::new();
        for entry in jwks["keys"].as_array().into_iter().flatten() {
            if entry["kty"] != "RSA" || entry["use"].as_str().is_some_and(|u| u != "sig") {
                continue;
            }
            let Ok(jwk) = serde_json::from_value::<Jwk>(entry.clone()) else {
                continue;
            };
            let (Some(kid), Ok(key)) = (jwk.common.key_id.clone(), DecodingKey::from_jwk(&jwk))
            else {
                continue;
            };
            keys.insert(kid, key);
        }
        if keys.is_empty() {
            return Err(TokenError::KeysUnavailable("no RSA signing keys".into()));
        }
        Ok(keys)
    }
}

fn is_fresh(cache: &KeyCache) -> bool {
    cache.fetched_at.is_some_and(|t| t.elapsed() < KEY_MAX_AGE)
}

/// The signed-in person for this request, set by [`require_sign_in`] in `entra` mode.
#[derive(Clone)]
pub struct SignedIn(pub Actor);

/// State for [`require_sign_in`].
#[derive(Clone)]
pub struct AuthLayer {
    pub pool: PgPool,
    pub mode: AuthMode,
}

/// Puts the auth mode on every request and, in `entra` mode, refuses any `/api`
/// route outside [`PUBLIC_PATHS`] without a valid token (401) or a PLM role (403).
pub async fn require_sign_in(
    State(layer): State<AuthLayer>,
    mut req: Request,
    next: Next,
) -> Response {
    req.extensions_mut().insert(layer.mode.clone());
    let AuthMode::Entra(entra) = &layer.mode else {
        return next.run(req).await;
    };
    let path = req.uri().path();
    if !path.starts_with("/api/") || PUBLIC_PATHS.contains(&path) {
        return next.run(req).await;
    }
    match authenticate(&layer.pool, entra, req.headers()).await {
        Ok(actor) => {
            req.extensions_mut().insert(SignedIn(actor));
            next.run(req).await
        }
        Err(e) => e.into_response(),
    }
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|t| !t.is_empty())
}

async fn authenticate(
    pool: &PgPool,
    entra: &EntraAuth,
    headers: &HeaderMap,
) -> Result<Actor, AppError> {
    let token = bearer_token(headers)
        .ok_or_else(|| AppError::Unauthorized("Sign in to continue.".into()))?;
    let claims = entra.verify(token).await?;
    let role = entra.role_for(&claims.roles).ok_or_else(|| {
        AppError::Forbidden(format!(
            "Your account has no PLM role yet. Ask IT to assign you {} or {} in the PLM app.",
            entra.settings.engineer_role, entra.settings.approver_role
        ))
    })?;
    let oid = claims.oid.clone().unwrap_or_default();
    let email = claims
        .preferred_username
        .clone()
        .or_else(|| claims.email.clone())
        .or_else(|| claims.upn.clone());
    let name = claims
        .name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .or_else(|| email.clone())
        .unwrap_or_else(|| "Unnamed user".to_string());
    Actor::upsert_signed_in(pool, &oid, &name, email.as_deref(), role).await
}
