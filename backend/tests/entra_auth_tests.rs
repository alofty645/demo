//! Entra ID sign-in (`AUTH_MODE=entra`) against a mock Entra: a local server
//! publishing a discovery document and signing keys, and tokens signed with
//! the test keys in `tests/fixtures/oidc-key-*.pem`.

use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Body,
    extract::State,
    http::{header, Method, Request, StatusCode},
    routing::get as route_get,
    Json, Router,
};
use http_body_util::BodyExt;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use plm_api::{
    auth::{AuthMode, EntraAuth, EntraSettings},
    build_router, build_router_with_auth,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::sync::RwLock;
use tower::ServiceExt;

const TENANT: &str = "11111111-2222-3333-4444-555555555555";
const CLIENT: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
const OTHER_TENANT: &str = "99999999-2222-3333-4444-555555555555";
const PRIYA: &str = "00000000-0000-7000-8000-000000000002";

const KEY_A: &str = include_str!("fixtures/oidc-key-a.pem");
const KEY_B: &str = include_str!("fixtures/oidc-key-b.pem");
const KEY_FORGED: &str = include_str!("fixtures/oidc-key-forged.pem");
const JWK_A: &str = include_str!("fixtures/oidc-key-a.jwk.json");
const JWK_B: &str = include_str!("fixtures/oidc-key-b.jwk.json");

// ---------------------------------------------------------------------------
// Mock Entra
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct MockEntra {
    keys: Arc<RwLock<Vec<Value>>>,
    key_fetches: Arc<AtomicUsize>,
    authority: String,
}

impl MockEntra {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr: SocketAddr = listener.local_addr().unwrap();
        let mock = MockEntra {
            keys: Arc::new(RwLock::new(vec![jwk(JWK_A)])),
            key_fetches: Arc::new(AtomicUsize::new(0)),
            authority: format!("http://{addr}/{TENANT}/v2.0"),
        };
        let app = Router::new()
            .route(
                &format!("/{TENANT}/v2.0/.well-known/openid-configuration"),
                route_get(|State(m): State<MockEntra>| async move {
                    Json(json!({
                        "issuer": m.authority,
                        "jwks_uri": m.authority.replace("/v2.0", "/discovery/v2.0/keys"),
                    }))
                }),
            )
            .route(
                &format!("/{TENANT}/discovery/v2.0/keys"),
                route_get(|State(m): State<MockEntra>| async move {
                    m.key_fetches.fetch_add(1, Ordering::SeqCst);
                    Json(json!({ "keys": *m.keys.read().await }))
                }),
            )
            .with_state(mock.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        mock
    }

    fn settings(&self) -> EntraSettings {
        let authority = self.authority.clone();
        EntraSettings::from_lookup(|k| match k {
            "ENTRA_TENANT_ID" => Some(TENANT.into()),
            "ENTRA_CLIENT_ID" => Some(CLIENT.into()),
            "ENTRA_AUTHORITY" => Some(authority.clone()),
            _ => None,
        })
        .unwrap()
    }

    fn app(&self, pool: PgPool) -> Router {
        let auth = EntraAuth::new(self.settings()).unwrap();
        build_router_with_auth(pool, AuthMode::Entra(Arc::new(auth)))
    }

    fn fetches(&self) -> usize {
        self.key_fetches.load(Ordering::SeqCst)
    }
}

fn jwk(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// Claims of a good access token for the PLM API; tests change one thing.
fn claims(mock: &MockEntra, oid: &str, roles: &[&str]) -> Value {
    json!({
        "iss": mock.authority,
        "aud": CLIENT,
        "tid": TENANT,
        "oid": oid,
        "sub": format!("sub-{oid}"),
        "name": "Morgan Reyes",
        "preferred_username": "morgan.reyes@example.com",
        "roles": roles,
        "scp": "access_as_user",
        "iat": now(),
        "nbf": now(),
        "exp": now() + 3600,
        "ver": "2.0",
    })
}

fn sign(claims: &Value, pem: &str, kid: &str) -> String {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(kid.to_string());
    encode(
        &header,
        claims,
        &EncodingKey::from_rsa_pem(pem.as_bytes()).unwrap(),
    )
    .unwrap()
}

fn token(claims: &Value) -> String {
    sign(claims, KEY_A, "test-key-a")
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    acting_as: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value, Option<String>) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    if let Some(a) = acting_as {
        builder = builder.header("X-Acting-As", a);
    }
    let req = match body {
        Some(b) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(b.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let www = res
        .headers()
        .get(header::WWW_AUTHENTICATE)
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, json, www)
}

async fn get(app: &Router, uri: &str, token: Option<&str>) -> (StatusCode, Value) {
    let (status, body, _) = call(app, Method::GET, uri, token, None, None).await;
    (status, body)
}

// ---------------------------------------------------------------------------
// Demo mode stays the default
// ---------------------------------------------------------------------------

#[sqlx::test(migrations = "./migrations")]
async fn demo_mode_is_default_and_unchanged(pool: PgPool) {
    let mode = AuthMode::from_lookup(|_| None).unwrap();
    assert!(!mode.is_entra());

    let app = build_router(pool);
    let (status, config) = get(&app, "/api/auth/config", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(config, json!({ "mode": "demo" }));

    let (status, me) = get(&app, "/api/me", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["name"], "Sam Lee");

    let (status, me, _) = call(&app, Method::GET, "/api/me", None, Some(PRIYA), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["name"], "Priya Shah");

    let (_, users) = get(&app, "/api/users", None).await;
    assert_eq!(users.as_array().unwrap().len(), 4);
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let pairs: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    move |k| {
        pairs
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
    }
}

#[test]
fn entra_settings_are_checked_at_startup() {
    let err = |pairs: &[(&str, &str)]| {
        AuthMode::from_lookup(lookup(pairs))
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default()
    };
    assert!(err(&[("AUTH_MODE", "entra")]).contains("ENTRA_TENANT_ID"));
    assert!(err(&[("AUTH_MODE", "entra"), ("ENTRA_TENANT_ID", TENANT)]).contains("ENTRA_CLIENT_ID"));
    assert!(err(&[
        ("AUTH_MODE", "entra"),
        ("ENTRA_TENANT_ID", "contoso.onmicrosoft.com"),
        ("ENTRA_CLIENT_ID", CLIENT)
    ])
    .contains("GUID"));
    assert!(err(&[
        ("AUTH_MODE", "entra"),
        ("ENTRA_TENANT_ID", TENANT),
        ("ENTRA_CLIENT_ID", CLIENT),
        ("ENTRA_AUTHORITY", "http://login.example.com/x/v2.0")
    ])
    .contains("https"));
    // Plain http only for this machine: a look-alike host is refused
    assert!(err(&[
        ("AUTH_MODE", "entra"),
        ("ENTRA_TENANT_ID", TENANT),
        ("ENTRA_CLIENT_ID", CLIENT),
        ("ENTRA_AUTHORITY", "http://localhost.example.com/x/v2.0")
    ])
    .contains("https"));
    assert!(AuthMode::from_lookup(lookup(&[
        ("AUTH_MODE", "entra"),
        ("ENTRA_TENANT_ID", TENANT),
        ("ENTRA_CLIENT_ID", CLIENT),
        ("ENTRA_AUTHORITY", "http://127.0.0.1:8099/x/v2.0"),
    ]))
    .is_ok());
    assert!(err(&[("AUTH_MODE", "okta")]).contains("AUTH_MODE"));

    let mode = AuthMode::from_lookup(lookup(&[
        ("AUTH_MODE", "Entra"),
        ("ENTRA_TENANT_ID", TENANT),
        ("ENTRA_CLIENT_ID", CLIENT),
    ]))
    .unwrap();
    let AuthMode::Entra(entra) = mode else {
        panic!("expected entra mode")
    };
    let s = &entra.settings;
    assert_eq!(
        s.authority,
        format!("https://login.microsoftonline.com/{TENANT}/v2.0")
    );
    assert_eq!(s.api_scope, format!("api://{CLIENT}/access_as_user"));
    assert_eq!(s.approver_role, "PLM.Approver");
    assert_eq!(s.engineer_role, "PLM.Engineer");
}

// ---------------------------------------------------------------------------
// Entra mode
// ---------------------------------------------------------------------------

#[sqlx::test(migrations = "./migrations")]
async fn public_routes_and_unsigned_requests(pool: PgPool) {
    let mock = MockEntra::start().await;
    let app = mock.app(pool);

    let (status, _) = get(&app, "/api/health", None).await;
    assert_eq!(status, StatusCode::OK);

    let (status, config) = get(&app, "/api/auth/config", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(config["mode"], "entra");
    assert_eq!(config["client_id"], CLIENT);
    assert_eq!(config["authority"], mock.authority);
    assert_eq!(
        config["scopes"],
        json!([format!("api://{CLIENT}/access_as_user")])
    );

    // Every other route needs a token, the demo header included.
    for uri in ["/api/me", "/api/item-types", "/api/users", "/api/approvals"] {
        let (status, body, www) = call(&app, Method::GET, uri, None, Some(PRIYA), None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(body["error"]["code"], "UNAUTHORIZED");
        assert_eq!(www.as_deref(), Some("Bearer"));
    }
    let (status, _, _) = call(
        &app,
        Method::POST,
        "/api/item-types",
        None,
        None,
        Some(json!({ "name": "X", "code_prefix": "X" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _, _) = call(
        &app,
        Method::GET,
        "/api/me",
        Some("not-a-token"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn signed_in_person_becomes_the_actor(pool: PgPool) {
    let mock = MockEntra::start().await;
    let app = mock.app(pool.clone());
    let engineer = token(&claims(&mock, "oid-morgan", &["PLM.Engineer"]));

    // The token decides who you are; X-Acting-As is ignored.
    let (status, me, _) = call(
        &app,
        Method::GET,
        "/api/me",
        Some(&engineer),
        Some(PRIYA),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["name"], "Morgan Reyes");
    assert_eq!(me["role"], "Engineer");
    let id = me["id"].as_str().unwrap().to_string();

    // Same person, same row.
    let (_, again) = get(&app, "/api/me", Some(&engineer)).await;
    assert_eq!(again["id"], id.as_str());

    let row: (String, Option<String>) =
        sqlx::query_as("SELECT entra_oid, email FROM users WHERE id = $1::uuid")
            .bind(&id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(row.0, "oid-morgan");
    assert_eq!(row.1.as_deref(), Some("morgan.reyes@example.com"));

    // Only people who have signed in are listed; demo users are hidden.
    let (_, users) = get(&app, "/api/users", Some(&engineer)).await;
    let names: Vec<&str> = users
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["Morgan Reyes"]);

    // Writes are attributed to the signed-in person.
    let (status, table, _) = call(
        &app,
        Method::POST,
        "/api/item-types",
        Some(&engineer),
        None,
        Some(json!({ "name": "Widgets", "code_prefix": "WID",
                     "fields": [{ "name": "Name", "data_type": "text" }] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{table}");
    let (status, item, _) = call(
        &app,
        Method::POST,
        "/api/item-types/widgets/items",
        Some(&engineer),
        None,
        Some(json!({ "properties": { "name": "Sprocket" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{item}");
    let (_, audit) = get(
        &app,
        &format!("/api/items/{}/audit", item["id"].as_str().unwrap()),
        Some(&engineer),
    )
    .await;
    let first = &audit.as_array().unwrap()[0];
    assert_eq!(first["changed_by"], "Morgan Reyes");
    assert_eq!(first["changed_by_id"], id.as_str());
}

#[sqlx::test(migrations = "./migrations")]
async fn role_comes_from_the_token_every_time(pool: PgPool) {
    let mock = MockEntra::start().await;
    let app = mock.app(pool);

    let (_, me) = get(
        &app,
        "/api/me",
        Some(&token(&claims(&mock, "oid-kim", &["PLM.Engineer"]))),
    )
    .await;
    assert_eq!(me["role"], "Engineer");

    // IT adds the Approver role: the next request has it, same user.
    let (_, promoted) = get(
        &app,
        "/api/me",
        Some(&token(&claims(
            &mock,
            "oid-kim",
            &["PLM.Engineer", "PLM.Approver"],
        ))),
    )
    .await;
    assert_eq!(promoted["role"], "Approver");
    assert_eq!(promoted["id"], me["id"]);

    // No PLM role at all: signed in, but not let in.
    let (status, body) = get(
        &app,
        "/api/me",
        Some(&token(&claims(&mock, "oid-guest", &[]))),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("PLM.Engineer"));
}

#[sqlx::test(migrations = "./migrations")]
async fn bad_tokens_are_refused(pool: PgPool) {
    let mock = MockEntra::start().await;
    let app = mock.app(pool);
    let good = claims(&mock, "oid-ok", &["PLM.Engineer"]);
    let (status, _) = get(&app, "/api/me", Some(&token(&good))).await;
    assert_eq!(status, StatusCode::OK);

    let with = |key: &str, value: Value| {
        let mut c = good.clone();
        c[key] = value;
        c
    };
    let without = |key: &str| {
        let mut c = good.clone();
        c.as_object_mut().unwrap().remove(key);
        c
    };

    let cases: Vec<(&str, String)> = vec![
        ("expired", token(&with("exp", json!(now() - 600)))),
        ("not yet valid", token(&with("nbf", json!(now() + 600)))),
        (
            "other audience",
            token(&with("aud", json!("api://something-else"))),
        ),
        (
            "other issuer",
            token(&with("iss", json!("https://evil.example.com/v2.0"))),
        ),
        ("other tenant", token(&with("tid", json!(OTHER_TENANT)))),
        ("ID token (no scope)", token(&without("scp"))),
        ("wrong scope", token(&with("scp", json!("User.Read")))),
        ("no object id", token(&without("oid"))),
        (
            "signed with an unpublished key",
            sign(&good, KEY_FORGED, "test-key-a"),
        ),
        ("unknown key id", sign(&good, KEY_FORGED, "test-key-forged")),
        (
            "HS256 with the client id as secret",
            encode(
                &{
                    let mut h = Header::new(Algorithm::HS256);
                    h.kid = Some("test-key-a".into());
                    h
                },
                &good,
                &EncodingKey::from_secret(CLIENT.as_bytes()).unwrap(),
            )
            .unwrap(),
        ),
    ];
    for (case, bad) in cases {
        let (status, body) = get(&app, "/api/me", Some(&bad)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{case}: {body}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn v1_access_tokens_are_accepted(pool: PgPool) {
    // An app registration left on v1 tokens: audience is the Application ID URI.
    let mock = MockEntra::start().await;
    let app = mock.app(pool);
    let mut c = claims(&mock, "oid-v1", &["PLM.Approver"]);
    c["aud"] = json!(format!("api://{CLIENT}"));
    let (status, me) = get(&app, "/api/me", Some(&token(&c))).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["role"], "Approver");
}

#[sqlx::test(migrations = "./migrations")]
async fn signing_key_rotation(pool: PgPool) {
    let mock = MockEntra::start().await;
    let auth = EntraAuth::new(mock.settings())
        .unwrap()
        .with_min_refetch_gap(Duration::ZERO);
    let app = build_router_with_auth(pool.clone(), AuthMode::Entra(Arc::new(auth)));
    let c = claims(&mock, "oid-rot", &["PLM.Engineer"]);

    let (status, _) = get(&app, "/api/me", Some(&token(&c))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = get(&app, "/api/me", Some(&token(&c))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mock.fetches(), 1, "keys are cached");

    // Entra publishes a new key and starts signing with it.
    mock.keys.write().await.push(jwk(JWK_B));
    let (status, _) = get(&app, "/api/me", Some(&sign(&c, KEY_B, "test-key-b"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        mock.fetches(),
        2,
        "an unknown key id fetches the keys again"
    );

    // With the default gap, a flood of unknown key ids fetches at most once more.
    let mock2 = MockEntra::start().await;
    let app2 = mock2.app(pool);
    let c2 = claims(&mock2, "oid-flood", &["PLM.Engineer"]);
    let (status, _) = get(&app2, "/api/me", Some(&token(&c2))).await;
    assert_eq!(status, StatusCode::OK);
    for _ in 0..5 {
        let (status, _) = get(&app2, "/api/me", Some(&sign(&c2, KEY_B, "test-key-b"))).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(mock2.fetches(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn unreachable_entra_is_503_not_401(pool: PgPool) {
    // Nothing listens on this port.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let authority = format!("http://127.0.0.1:{port}/{TENANT}/v2.0");
    let settings = EntraSettings::from_lookup(|k| match k {
        "ENTRA_TENANT_ID" => Some(TENANT.into()),
        "ENTRA_CLIENT_ID" => Some(CLIENT.into()),
        "ENTRA_AUTHORITY" => Some(authority.clone()),
        _ => None,
    })
    .unwrap();
    let app = build_router_with_auth(
        pool,
        AuthMode::Entra(Arc::new(EntraAuth::new(settings).unwrap())),
    );
    let mut c = json!({});
    c["iss"] = json!(authority);
    let (status, body) = get(&app, "/api/me", Some(&token(&c))).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "SERVICE_UNAVAILABLE");
}
