//! Helpers for tests that need a logged-in user or a Keycloak to talk to.
//!
//! Sessions are created through the tower-sessions store API, never as hand-written bytes, so
//! they are exactly what the real login would store.

#![allow(dead_code)]

use axum::{
    Form, Json, Router,
    extract::State,
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use backend::auth::policy::Role;
use backend::auth::session::{SESSION_KEY, SessionData, unix_now};
use base64::Engine as _;
use chrono::Utc;
use openidconnect::core::{
    CoreIdToken, CoreIdTokenClaims, CoreJwsSigningAlgorithm, CoreRsaPrivateSigningKey,
};
use openidconnect::{
    Audience, EmptyAdditionalClaims, EndUserUsername, IssuerUrl, JsonWebKeyId, Nonce,
    PrivateSigningKey, StandardClaims, SubjectIdentifier,
};
use rsa::pkcs1::EncodeRsaPrivateKey;
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tower_sessions::SessionStore;
use tower_sessions::cookie::time::{Duration, OffsetDateTime};
use tower_sessions::session::{Id, Record};
use uuid::Uuid;

/// Session data for a user who just logged in, with an access token that stays valid for an
/// hour (so no test triggers a refresh by accident).
pub fn session_data(user_id: Uuid, role: Role) -> SessionData {
    let now = unix_now();
    SessionData {
        user_id,
        user_name: format!("user-{user_id}"),
        role,
        refresh_token: "refresh".into(),
        access_expires_at: now + 3600,
        started_at: now,
    }
}

/// Stores `data` as a new session in `store` and returns the cookie header value
/// (`session=<id>`) that selects it.
pub async fn mint_data_in<S: SessionStore>(store: &S, data: &SessionData) -> String {
    let mut record = Record {
        id: Id::default(),
        data: HashMap::from([(SESSION_KEY.to_string(), serde_json::to_value(data).unwrap())]),
        expiry_date: OffsetDateTime::now_utc() + Duration::hours(1),
    };
    store.create(&mut record).await.expect("create session");
    format!("session={}", record.id)
}

/// Stores a fresh logged-in session for `user_id` with `role` and returns its cookie header
/// value.
pub async fn mint_session_in<S: SessionStore>(store: &S, user_id: Uuid, role: Role) -> String {
    mint_data_in(store, &session_data(user_id, role)).await
}

/// Starts `router` on a random local port and returns its base URL (`http://127.0.0.1:port`).
pub async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

/// The form fields of each request a fake endpoint has received, oldest first.
pub type FormLog = Arc<Mutex<Vec<HashMap<String, String>>>>;

/// A Keycloak stand-in that speaks enough OpenID Connect for the backend's login: discovery, a
/// key set, and a token endpoint that issues really signed ID tokens.
///
/// Tests steer it with [`FakeKeycloak::expect_login`], [`FakeKeycloak::rotate_key`] and
/// [`FakeKeycloak::refuse_tokens`].
pub struct FakeKeycloak {
    /// The issuer URL to put in `AuthConfig`.
    pub issuer: String,
    /// How many requests the token endpoint has received.
    pub token_calls: Arc<AtomicUsize>,
    /// The form fields of every request the end-session (logout) endpoint has received.
    pub logout_requests: FormLog,
    state: Arc<Mutex<FakeState>>,
}

/// What the fake issues next. Changed by the tests through [`FakeKeycloak`].
struct FakeState {
    key: CoreRsaPrivateSigningKey,
    /// The nonce the next authorization-code ID token carries.
    nonce: String,
    sub: String,
    username: String,
    roles: Vec<String>,
    /// When set, the token endpoint fails every request in this way.
    refuse_with: Option<TokenFailure>,
}

/// How the fake token endpoint fails when told to.
enum TokenFailure {
    /// A JSON error body like Keycloak's own, e.g. `invalid_grant` or `server_error`.
    JsonError { status: u16, error: String },
    /// An HTML page, like the 502 or 503 an ingress or proxy serves when Keycloak is down.
    Html { status: u16 },
}

/// Generates a throwaway RSA signing key. Slow in debug builds (about a second).
fn new_signing_key() -> CoreRsaPrivateSigningKey {
    let key = rsa::RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 2048).expect("generate key");
    let pem = key
        .to_pkcs1_pem(rsa::pkcs8::LineEnding::LF)
        .expect("encode key");
    let kid = JsonWebKeyId::new(Uuid::new_v4().to_string());
    CoreRsaPrivateSigningKey::from_pem(&pem, Some(kid)).expect("load key")
}

/// Builds the unsigned access token the fake hands out: a JWT-shaped string whose payload carries
/// the realm roles, which is all the backend reads from it.
fn fake_access_token(roles: &[String]) -> String {
    let enc = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let payload = json!({"realm_access": {"roles": roles}}).to_string();
    format!("{}.{}.unsigned", enc.encode("{}"), enc.encode(payload))
}

/// Answers `POST .../token` for both the code and the refresh grant.
async fn fake_token_endpoint(
    State((state, calls, issuer)): State<(Arc<Mutex<FakeState>>, Arc<AtomicUsize>, String)>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    calls.fetch_add(1, Ordering::SeqCst);
    let st = state.lock().unwrap();
    match &st.refuse_with {
        Some(TokenFailure::JsonError { status, error }) => {
            let status = StatusCode::from_u16(*status).expect("valid status");
            return (status, Json(json!({"error": error}))).into_response();
        }
        Some(TokenFailure::Html { status }) => {
            let status = StatusCode::from_u16(*status).expect("valid status");
            return (status, Html("<html><body>502 Bad Gateway</body></html>")).into_response();
        }
        None => {}
    }
    let now = Utc::now();
    let is_code_grant = form.get("grant_type").map(String::as_str) == Some("authorization_code");
    let mut claims = CoreIdTokenClaims::new(
        IssuerUrl::new(issuer).unwrap(),
        vec![Audience::new("trading-app".to_string())],
        now + chrono::Duration::minutes(5),
        now,
        StandardClaims::new(SubjectIdentifier::new(st.sub.clone()))
            .set_preferred_username(Some(EndUserUsername::new(st.username.clone()))),
        EmptyAdditionalClaims {},
    );
    if is_code_grant {
        claims = claims.set_nonce(Some(Nonce::new(st.nonce.clone())));
    }
    let id_token = CoreIdToken::new(
        claims,
        &st.key,
        CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
        None,
        None,
    )
    .expect("sign id token");
    let n = calls.load(Ordering::SeqCst);
    Json(json!({
        "access_token": fake_access_token(&st.roles),
        "token_type": "Bearer",
        "expires_in": 300,
        "refresh_token": format!("refresh-{n}"),
        "id_token": id_token.to_string(),
    }))
    .into_response()
}

impl FakeKeycloak {
    /// Starts the fake on a random local port. It accepts any login until told otherwise; use
    /// [`FakeKeycloak::expect_login`] to say who logs in and with which nonce.
    pub async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let issuer = format!("{base}/realms/t");
        let state = Arc::new(Mutex::new(FakeState {
            key: new_signing_key(),
            nonce: String::new(),
            sub: "fake-sub".into(),
            username: "fake-user".into(),
            roles: vec!["user".into()],
            refuse_with: None,
        }));
        let token_calls = Arc::new(AtomicUsize::new(0));

        let doc = json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/protocol/openid-connect/auth"),
            "token_endpoint": format!("{issuer}/protocol/openid-connect/token"),
            "jwks_uri": format!("{issuer}/protocol/openid-connect/certs"),
            "end_session_endpoint": format!("{issuer}/protocol/openid-connect/logout"),
            "response_types_supported": ["code"],
            "subject_types_supported": ["public"],
            "id_token_signing_alg_values_supported": ["RS256"],
        });
        let logout_requests = Arc::new(Mutex::new(Vec::new()));
        let jwks_state = state.clone();
        let router = Router::new()
            .route(
                "/realms/t/.well-known/openid-configuration",
                get(move || {
                    let doc = doc.clone();
                    async move { Json(doc) }
                }),
            )
            .route(
                "/realms/t/protocol/openid-connect/certs",
                get(move || {
                    let jwk = jwks_state.lock().unwrap().key.as_verification_key();
                    async move { Json(json!({"keys": [jwk]})) }
                }),
            )
            .route(
                "/realms/t/protocol/openid-connect/token",
                post(fake_token_endpoint),
            )
            .route(
                "/realms/t/protocol/openid-connect/logout",
                post(
                    |State(seen): State<FormLog>,
                     Form(form): Form<HashMap<String, String>>| async move {
                        seen.lock().unwrap().push(form);
                        StatusCode::NO_CONTENT
                    },
                )
                .with_state(logout_requests.clone()),
            )
            .with_state((state.clone(), token_calls.clone(), issuer.clone()));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            issuer,
            token_calls,
            logout_requests,
            state,
        }
    }

    /// Sets who the next code login is for. `nonce` must be the one from the login URL.
    pub fn expect_login(&self, nonce: &str, sub: &str, username: &str, roles: &[&str]) {
        let mut st = self.state.lock().unwrap();
        st.nonce = nonce.to_string();
        st.sub = sub.to_string();
        st.username = username.to_string();
        st.roles = roles.iter().map(|r| r.to_string()).collect();
    }

    /// Sets the realm roles in the tokens issued from now on (for refresh tests).
    pub fn set_roles(&self, roles: &[&str]) {
        self.state.lock().unwrap().roles = roles.iter().map(|r| r.to_string()).collect();
    }

    /// Replaces the signing key, as a key rotation in Keycloak does. The key set and all tokens
    /// issued from now on use the new key.
    pub fn rotate_key(&self) {
        self.state.lock().unwrap().key = new_signing_key();
    }

    /// Makes the token endpoint answer every request with `status` and `invalid_grant`, which is
    /// how Keycloak refuses a revoked or unknown code or refresh token.
    pub fn refuse_tokens(&self, status: u16) {
        self.fail_tokens_with_error(status, "invalid_grant");
    }

    /// Makes the token endpoint answer every request with `status` and a JSON error body
    /// carrying `error`, such as `server_error`.
    pub fn fail_tokens_with_error(&self, status: u16, error: &str) {
        self.state.lock().unwrap().refuse_with = Some(TokenFailure::JsonError {
            status,
            error: error.to_string(),
        });
    }

    /// Makes the token endpoint answer every request with `status` and an HTML page, as a proxy
    /// in front of a down Keycloak does.
    pub fn fail_tokens_with_html(&self, status: u16) {
        self.state.lock().unwrap().refuse_with = Some(TokenFailure::Html { status });
    }
}

/// Starts a fake Keycloak whose token endpoint refuses every request with `token_status`.
///
/// Returns the issuer URL to put in `AuthConfig`, and a counter of token requests received.
pub async fn spawn_fake_keycloak(token_status: u16) -> (String, Arc<AtomicUsize>) {
    let fake = FakeKeycloak::start().await;
    fake.refuse_tokens(token_status);
    (fake.issuer.clone(), fake.token_calls.clone())
}

/// Stores a fresh logged-in session for `user_id` with `role` in the Redis at `redis_url` (the
/// same one the backend under test uses) and returns its cookie header value.
pub async fn mint_session(redis_url: &str, user_id: Uuid, role: Role) -> String {
    let store = backend::auth::session::connect_session_store(redis_url)
        .await
        .expect("connect session redis");
    mint_session_in(&store, user_id, role).await
}
