//! Tests for the Keycloak login that need Postgres but no running backend: the user upsert, the
//! `AuthUser`/`AdminUser` extractors, the Origin check and the `/auth/*` endpoints, served by
//! small in-process apps. The route policy of the real API is in `auth_routes_test.rs`.

use backend::auth::users::upsert_user;
use sqlx::PgPool;
use uuid::Uuid;

/// Connects to the test database and applies the migrations.
async fn pool() -> PgPool {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5433/backend".to_string());
    let pool = PgPool::connect(&url).await.expect("connect to postgres");
    sqlx::migrate!().run(&pool).await.expect("migrations");
    pool
}

/// A Keycloak `sub` that no other test run has used.
fn fresh_sub() -> String {
    format!("sub-{}", Uuid::new_v4())
}

// --- upsert_user ----------------------------------------------------------------------

#[tokio::test]
async fn every_login_rewrites_the_house_flag() {
    let pool = pool().await;
    let sub = fresh_sub();
    let flag = |id: Uuid| {
        sqlx::query_scalar::<_, bool>("SELECT is_house FROM users WHERE user_id = $1")
            .bind(id)
            .fetch_one(&pool)
    };
    let id = upsert_user(&pool, &sub, "h", true).await.unwrap();
    assert!(flag(id).await.unwrap());
    upsert_user(&pool, &sub, "h", false).await.unwrap();
    assert!(!flag(id).await.unwrap());
}

#[tokio::test]
async fn first_login_creates_user() {
    let pool = pool().await;
    let sub = fresh_sub();
    let id = upsert_user(&pool, &sub, "alice", false).await.unwrap();
    let (name, stored_sub): (String, Option<String>) =
        sqlx::query_as("SELECT user_name, keycloak_sub FROM users WHERE user_id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(name, "alice");
    assert_eq!(stored_sub.as_deref(), Some(sub.as_str()));
}

#[tokio::test]
async fn second_login_returns_same_user_id() {
    let pool = pool().await;
    let sub = fresh_sub();
    let first = upsert_user(&pool, &sub, "alice", false).await.unwrap();
    let second = upsert_user(&pool, &sub, "alice", false).await.unwrap();
    assert_eq!(first, second);
}

#[tokio::test]
async fn username_change_is_copied() {
    let pool = pool().await;
    let sub = fresh_sub();
    let id = upsert_user(&pool, &sub, "alice", false).await.unwrap();
    upsert_user(&pool, &sub, "alice2", false).await.unwrap();
    let name: String = sqlx::query_scalar("SELECT user_name FROM users WHERE user_id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(name, "alice2");
}

#[tokio::test]
async fn concurrent_first_logins_create_one_row() {
    let pool = pool().await;
    let sub = fresh_sub();
    let mut tasks = Vec::new();
    for _ in 0..10 {
        let (pool, sub) = (pool.clone(), sub.clone());
        tasks.push(tokio::spawn(async move {
            upsert_user(&pool, &sub, "bob", false).await.unwrap()
        }));
    }
    let mut ids = Vec::new();
    for t in tasks {
        ids.push(t.await.unwrap());
    }
    assert!(
        ids.iter().all(|i| *i == ids[0]),
        "all callers see one user id: {ids:?}"
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE keycloak_sub = $1")
        .bind(&sub)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

// --- the AuthUser / AdminUser extractors and the Origin check ---------------------------

mod common;

use axum::{
    Json, Router,
    extract::FromRef,
    middleware::from_fn_with_state,
    routing::{get, post},
};
use backend::auth::AuthState;
use backend::auth::config::AuthConfig;
use backend::auth::extract::{AdminUser, require_origin};
use backend::auth::policy::{AuthUser, Role};
use backend::auth::session::{session_layer, unix_now};
use common::auth::{
    FakeKeycloak, mint_data_in, mint_session_in, serve, session_data, spawn_fake_keycloak,
};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tower_sessions::{MemoryStore, SessionStore};

const ORIGIN: &str = "http://localhost:3000";

/// State of the small test apps: only what the auth code needs.
#[derive(Clone)]
struct TestState {
    auth: Arc<AuthState>,
    pool: PgPool,
}

impl FromRef<TestState> for PgPool {
    /// Gives the auth handlers the database pool, like `AppState` does in the real app.
    fn from_ref(s: &TestState) -> Self {
        s.pool.clone()
    }
}

impl FromRef<TestState> for Arc<AuthState> {
    /// Gives the extractors the auth state, like `AppState` does in the real app.
    fn from_ref(s: &TestState) -> Self {
        s.auth.clone()
    }
}

/// A config that points at `issuer` and allows `ORIGIN`.
fn test_config(issuer: &str) -> AuthConfig {
    AuthConfig {
        issuer_url: issuer.into(),
        client_id: "trading-app".into(),
        client_secret: "secret".into(),
        redirect_url: format!("{ORIGIN}/api/v1/auth/callback"),
        frontend_url: format!("{ORIGIN}/"),
        allowed_origin: ORIGIN.into(),
        cookie_secure: false,
        session_idle: std::time::Duration::from_secs(1800),
        session_max: std::time::Duration::from_secs(8 * 3600),
        ca_file: None,
    }
}

/// Starts a small app with `GET /me` (any user), `GET /admin` (admins) and `POST /write` (any
/// user), wrapped in the session layer and the Origin check. Returns its URL and the session
/// store, so tests can mint sessions.
async fn start_app(issuer: &str) -> (String, MemoryStore) {
    start_app_with(test_config(issuer)).await
}

/// Like [`start_app`], with a hand-built config. The app also mounts the real `/auth/*` routes.
async fn start_app_with(config: AuthConfig) -> (String, MemoryStore) {
    let auth = Arc::new(AuthState::new(config));
    let store = MemoryStore::default();
    let router = Router::new()
        .nest("/auth", backend::auth::handlers::router())
        .route(
            "/me",
            get(|u: AuthUser| async move { Json(json!({"user_id": u.user_id, "role": u.role})) }),
        )
        .route("/admin", get(|AdminUser(_): AdminUser| async { "ok" }))
        .route("/write", post(|_: AuthUser| async { "ok" }))
        .with_state(TestState {
            auth: auth.clone(),
            pool: pool().await,
        })
        .layer(from_fn_with_state(auth.clone(), require_origin))
        .layer(session_layer(&auth.config, store.clone()));
    (serve(router).await, store)
}

/// An issuer nobody listens on, for tests that must not reach Keycloak.
const NO_KEYCLOAK: &str = "http://127.0.0.1:9/realms/none";

#[tokio::test]
async fn no_cookie_is_401() {
    let (url, _) = start_app(NO_KEYCLOAK).await;
    let res = reqwest::get(format!("{url}/me")).await.unwrap();
    assert_eq!(res.status(), 401);
}

#[tokio::test]
async fn garbage_cookie_is_401() {
    let (url, _) = start_app(NO_KEYCLOAK).await;
    let res = reqwest::Client::new()
        .get(format!("{url}/me"))
        .header("Cookie", "session=not-a-real-session-id")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401);
}

#[tokio::test]
async fn valid_session_returns_user() {
    let (url, store) = start_app(NO_KEYCLOAK).await;
    let id = Uuid::new_v4();
    let cookie = mint_session_in(&store, id, Role::User).await;
    let res = reqwest::Client::new()
        .get(format!("{url}/me"))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: serde_json::Value = res.json().await.unwrap();
    assert_eq!(body["user_id"], id.to_string());
    assert_eq!(body["role"], "user");
}

#[tokio::test]
async fn expired_absolute_session_is_401() {
    let (url, store) = start_app(NO_KEYCLOAK).await;
    let mut data = session_data(Uuid::new_v4(), Role::User);
    data.started_at = unix_now() - 9 * 3600;
    let cookie = mint_data_in(&store, &data).await;
    let c = reqwest::Client::new();
    for _ in 0..2 {
        let res = c
            .get(format!("{url}/me"))
            .header("Cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 401);
    }
}

#[tokio::test]
async fn admin_route_with_user_role_is_403() {
    let (url, store) = start_app(NO_KEYCLOAK).await;
    let cookie = mint_session_in(&store, Uuid::new_v4(), Role::User).await;
    let res = reqwest::Client::new()
        .get(format!("{url}/admin"))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
}

#[tokio::test]
async fn admin_route_with_admin_role_ok() {
    let (url, store) = start_app(NO_KEYCLOAK).await;
    let cookie = mint_session_in(&store, Uuid::new_v4(), Role::Admin).await;
    let res = reqwest::Client::new()
        .get(format!("{url}/admin"))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
}

#[tokio::test]
async fn post_without_origin_is_403() {
    let (url, store) = start_app(NO_KEYCLOAK).await;
    let cookie = mint_session_in(&store, Uuid::new_v4(), Role::User).await;
    let c = reqwest::Client::new();
    let res = c
        .post(format!("{url}/write"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
    let res = c
        .post(format!("{url}/write"))
        .header("Cookie", &cookie)
        .header("Origin", "http://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
}

#[tokio::test]
async fn post_with_matching_origin_is_ok() {
    let (url, store) = start_app(NO_KEYCLOAK).await;
    let cookie = mint_session_in(&store, Uuid::new_v4(), Role::User).await;
    let res = reqwest::Client::new()
        .post(format!("{url}/write"))
        .header("Cookie", cookie)
        .header("Origin", ORIGIN)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
}

#[tokio::test]
async fn get_without_origin_is_ok() {
    let (url, store) = start_app(NO_KEYCLOAK).await;
    let cookie = mint_session_in(&store, Uuid::new_v4(), Role::User).await;
    let res = reqwest::Client::new()
        .get(format!("{url}/me"))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
}

#[tokio::test]
async fn refresh_refused_destroys_session() {
    let (issuer, token_calls) = spawn_fake_keycloak(400).await;
    let (url, store) = start_app(&issuer).await;
    let mut data = session_data(Uuid::new_v4(), Role::User);
    data.access_expires_at = unix_now() - 10;
    let cookie = mint_data_in(&store, &data).await;
    let c = reqwest::Client::new();
    let first = c
        .get(format!("{url}/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), 401);
    let second = c
        .get(format!("{url}/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), 401);
    assert_eq!(
        token_calls.load(Ordering::SeqCst),
        1,
        "the session was gone, so no second refresh"
    );
    let id = cookie.trim_start_matches("session=").parse().unwrap();
    assert!(store.load(&id).await.unwrap().is_none());
}

#[tokio::test]
async fn refresh_with_keycloak_down_is_503_and_keeps_session() {
    let (url, store) = start_app(NO_KEYCLOAK).await;
    let mut data = session_data(Uuid::new_v4(), Role::User);
    data.access_expires_at = unix_now() - 10;
    let cookie = mint_data_in(&store, &data).await;
    let res = reqwest::Client::new()
        .get(format!("{url}/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 503);
    let id = cookie.trim_start_matches("session=").parse().unwrap();
    assert!(store.load(&id).await.unwrap().is_some());
}

// --- /auth/login, /auth/callback, /auth/logout, /auth/me --------------------------------

/// `/auth/me` for a caller who is not logged in: a normal answer saying nobody.
async fn assert_nobody(me: reqwest::Response) {
    assert_eq!(me.status(), 200);
    let body: serde_json::Value = me.json().await.unwrap();
    assert!(body.is_null(), "expected nobody, got {body}");
}

/// A client that does not follow redirects, so tests can read the `Location` header.
fn no_redirects() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

/// Starts `/auth/login` against a fake Keycloak and returns the `session=...` cookie the backend
/// set, and the `state` and `nonce` it put in the Keycloak URL.
async fn begin_login(url: &str) -> (String, String, String) {
    let res = no_redirects()
        .get(format!("{url}/auth/login"))
        .send()
        .await
        .unwrap();
    assert!(res.status().is_redirection(), "got {}", res.status());
    let cookie = res
        .headers()
        .get("set-cookie")
        .expect("login sets a session cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let location = res.headers()["location"].to_str().unwrap().to_string();
    let param = |name: &str| {
        reqwest::Url::parse(&location)
            .unwrap()
            .query_pairs()
            .find(|(k, _)| k == name)
            .unwrap_or_else(|| panic!("{name} in Keycloak URL"))
            .1
            .into_owned()
    };
    (cookie, param("state"), param("nonce"))
}

#[tokio::test]
async fn login_redirects_to_keycloak_and_sets_a_locked_down_cookie() {
    let (issuer, _) = spawn_fake_keycloak(400).await;
    let (url, _) = start_app(&issuer).await;
    let res = no_redirects()
        .get(format!("{url}/auth/login"))
        .send()
        .await
        .unwrap();
    assert!(res.status().is_redirection());
    let location = res.headers()["location"].to_str().unwrap();
    assert!(
        location.starts_with(&format!("{issuer}/protocol/openid-connect/auth?")),
        "{location}"
    );
    assert!(location.contains("code_challenge_method=S256"));
    let cookie = res.headers()["set-cookie"].to_str().unwrap();
    assert!(cookie.starts_with("session="), "{cookie}");
    assert!(cookie.contains("HttpOnly"), "{cookie}");
    assert!(cookie.contains("SameSite=Lax"), "{cookie}");
    assert!(cookie.contains("Path=/"), "{cookie}");
    assert!(!cookie.contains("Secure"), "{cookie}");
}

#[tokio::test]
async fn secure_cookie_flag_follows_config() {
    let (issuer, _) = spawn_fake_keycloak(400).await;
    let mut cfg = test_config(&issuer);
    cfg.cookie_secure = true;
    let (url, _) = start_app_with(cfg).await;
    let res = no_redirects()
        .get(format!("{url}/auth/login"))
        .send()
        .await
        .unwrap();
    let cookie = res.headers()["set-cookie"].to_str().unwrap();
    assert!(cookie.contains("Secure"), "{cookie}");
}

#[tokio::test]
async fn login_returns_503_when_keycloak_unreachable() {
    let (url, _) = start_app(NO_KEYCLOAK).await;
    let res = no_redirects()
        .get(format!("{url}/auth/login"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 503);
}

#[tokio::test]
async fn callback_without_pre_login_is_400() {
    let (url, _) = start_app(NO_KEYCLOAK).await;
    let res = reqwest::get(format!("{url}/auth/callback?code=c&state=s"))
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
}

#[tokio::test]
async fn callback_with_wrong_state_is_400_and_creates_no_session() {
    let (issuer, token_calls) = spawn_fake_keycloak(400).await;
    let (url, _) = start_app(&issuer).await;
    let (cookie, _state, _nonce) = begin_login(&url).await;
    let c = reqwest::Client::new();
    let res = c
        .get(format!("{url}/auth/callback?code=c&state=WRONG"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    assert_eq!(
        token_calls.load(Ordering::SeqCst),
        0,
        "no code exchange on a bad state"
    );
    let me = c
        .get(format!("{url}/auth/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_nobody(me).await;
}

#[tokio::test]
async fn callback_replay_is_400() {
    let (issuer, _) = spawn_fake_keycloak(400).await;
    let (url, _) = start_app(&issuer).await;
    let (cookie, state, _nonce) = begin_login(&url).await;
    let c = reqwest::Client::new();
    let first = c
        .get(format!("{url}/auth/callback?code=c&state={state}"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), 401, "Keycloak refuses the made-up code");
    let again = c
        .get(format!("{url}/auth/callback?code=c&state={state}"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(again.status(), 400, "the saved login values are single-use");
}

#[tokio::test]
async fn callback_error_from_keycloak_goes_back_to_frontend_without_session() {
    let (issuer, _) = spawn_fake_keycloak(400).await;
    let (url, _) = start_app(&issuer).await;
    let (cookie, _, _) = begin_login(&url).await;
    let c = no_redirects();
    let res = c
        .get(format!("{url}/auth/callback?error=access_denied"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert!(res.status().is_redirection());
    assert_eq!(res.headers()["location"], format!("{ORIGIN}/").as_str());
    let me = c
        .get(format!("{url}/auth/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_nobody(me).await;
}

#[tokio::test]
async fn me_without_session_is_null() {
    let (url, _) = start_app(NO_KEYCLOAK).await;
    let res = reqwest::get(format!("{url}/auth/me")).await.unwrap();
    assert_nobody(res).await;
}

#[tokio::test]
async fn me_returns_user_for_valid_session() {
    let (url, store) = start_app(NO_KEYCLOAK).await;
    let id = Uuid::new_v4();
    let cookie = mint_session_in(&store, id, Role::Admin).await;
    let res = reqwest::Client::new()
        .get(format!("{url}/auth/me"))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: serde_json::Value = res.json().await.unwrap();
    assert_eq!(body["user_id"], id.to_string());
    assert_eq!(body["user_name"], format!("user-{id}"));
    assert_eq!(body["role"], "admin");
}

#[tokio::test]
async fn logout_ends_the_keycloak_session_and_clears_ours() {
    let fake = FakeKeycloak::start().await;
    let (url, store) = start_app(&fake.issuer).await;
    let cookie = mint_session_in(&store, Uuid::new_v4(), Role::User).await;
    let c = reqwest::Client::new();
    let res = c
        .post(format!("{url}/auth/logout"))
        .header("Cookie", &cookie)
        .header("Origin", ORIGIN)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 204);
    assert!(
        res.text().await.unwrap().is_empty(),
        "no token or URL is sent to the browser"
    );

    let seen = fake.logout_requests.lock().unwrap().clone();
    assert_eq!(
        seen.len(),
        1,
        "the backend ends the Keycloak session itself"
    );
    assert_eq!(seen[0]["refresh_token"], "refresh");
    assert_eq!(seen[0]["client_id"], "trading-app");
    assert_eq!(seen[0]["client_secret"], "secret");

    let me = c
        .get(format!("{url}/auth/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_nobody(me).await;
}

#[tokio::test]
async fn logout_with_keycloak_down_still_clears_session() {
    let (url, store) = start_app(NO_KEYCLOAK).await;
    let cookie = mint_session_in(&store, Uuid::new_v4(), Role::User).await;
    let c = reqwest::Client::new();
    let res = c
        .post(format!("{url}/auth/logout"))
        .header("Cookie", &cookie)
        .header("Origin", ORIGIN)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 204);
    let me = c
        .get(format!("{url}/auth/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_nobody(me).await;
}

#[tokio::test]
async fn logout_needs_origin() {
    let (url, store) = start_app(NO_KEYCLOAK).await;
    let cookie = mint_session_in(&store, Uuid::new_v4(), Role::User).await;
    let res = reqwest::Client::new()
        .post(format!("{url}/auth/logout"))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
}

// --- a full login against a fake Keycloak that signs real ID tokens -------------------------

/// Pulls the `session=<id>` pair out of a response's `Set-Cookie` header.
fn session_cookie_of(res: &reqwest::Response) -> String {
    res.headers()
        .get("set-cookie")
        .expect("a Set-Cookie header")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// Runs a whole login as `username` with `roles`: `/auth/login`, then `/auth/callback` with a
/// code the fake accepts. Returns the cookie of the new session and the Keycloak `sub` used.
async fn log_in(
    url: &str,
    fake: &FakeKeycloak,
    username: &str,
    roles: &[&str],
) -> (String, String) {
    let (login_cookie, state, nonce) = begin_login(url).await;
    let sub = format!("sub-{}", Uuid::new_v4());
    fake.expect_login(&nonce, &sub, username, roles);
    let res = no_redirects()
        .get(format!("{url}/auth/callback?code=good-code&state={state}"))
        .header("Cookie", &login_cookie)
        .send()
        .await
        .unwrap();
    assert!(
        res.status().is_redirection(),
        "callback answered {}",
        res.status()
    );
    assert_eq!(res.headers()["location"], format!("{ORIGIN}/").as_str());
    let cookie = session_cookie_of(&res);
    assert_ne!(cookie, login_cookie, "the session id is rotated at login");
    (cookie, sub)
}

#[tokio::test]
async fn successful_login_creates_the_user_and_a_session() {
    let fake = FakeKeycloak::start().await;
    let (url, _) = start_app(&fake.issuer).await;
    let (cookie, sub) = log_in(&url, &fake, "alice", &["user", "offline_access"]).await;

    let me = reqwest::Client::new()
        .get(format!("{url}/auth/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(me.status(), 200);
    let body: serde_json::Value = me.json().await.unwrap();
    assert_eq!(body["user_name"], "alice");
    assert_eq!(body["role"], "user");

    let (stored_id, stored_name): (Uuid, String) =
        sqlx::query_as("SELECT user_id, user_name FROM users WHERE keycloak_sub = $1")
            .bind(&sub)
            .fetch_one(&pool().await)
            .await
            .expect("the user row exists");
    assert_eq!(body["user_id"], stored_id.to_string());
    assert_eq!(stored_name, "alice");
}

#[tokio::test]
async fn admin_role_comes_from_the_realm_roles() {
    let fake = FakeKeycloak::start().await;
    let (url, _) = start_app(&fake.issuer).await;
    let (cookie, _) = log_in(&url, &fake, "root", &["user", "admin"]).await;
    let res = reqwest::Client::new()
        .get(format!("{url}/admin"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "an admin passes the admin guard");
}

#[tokio::test]
async fn keycloak_key_rotation_between_logins_is_picked_up() {
    let fake = FakeKeycloak::start().await;
    let (url, _) = start_app(&fake.issuer).await;
    log_in(&url, &fake, "before", &["user"]).await;

    fake.rotate_key();

    let (cookie, _) = log_in(&url, &fake, "after", &["user"]).await;
    let me = reqwest::Client::new()
        .get(format!("{url}/auth/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(
        me.status(),
        200,
        "login with the rotated key works without a restart"
    );
}

#[tokio::test]
async fn refresh_picks_up_a_role_change_and_a_new_expiry() {
    let fake = FakeKeycloak::start().await;
    let (url, store) = start_app(&fake.issuer).await;
    let mut data = session_data(Uuid::new_v4(), Role::User);
    data.access_expires_at = unix_now() - 10;
    let cookie = mint_data_in(&store, &data).await;
    fake.set_roles(&["user", "admin"]);

    let c = reqwest::Client::new();
    let first = c
        .get(format!("{url}/auth/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), 200);
    let body: serde_json::Value = first.json().await.unwrap();
    assert_eq!(
        body["role"], "admin",
        "the role was re-read from the refreshed token"
    );

    let second = c
        .get(format!("{url}/auth/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), 200);
    assert_eq!(
        fake.token_calls.load(Ordering::SeqCst),
        1,
        "the new expiry avoids a second refresh"
    );
}

// --- Keycloak failing in ways other than "refused" or "unreachable" -------------------------

/// Sends `GET /auth/me` with an expired access token while the fake Keycloak fails its token
/// endpoint with `fail`. Returns the status, and whether the session still exists afterwards.
async fn refresh_while_keycloak_fails(fail: impl FnOnce(&FakeKeycloak)) -> (u16, bool) {
    let fake = FakeKeycloak::start().await;
    let (url, store) = start_app(&fake.issuer).await;
    let mut data = session_data(Uuid::new_v4(), Role::User);
    data.access_expires_at = unix_now() - 10;
    let cookie = mint_data_in(&store, &data).await;
    fail(&fake);
    let res = reqwest::Client::new()
        .get(format!("{url}/auth/me"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    let id = cookie.trim_start_matches("session=").parse().unwrap();
    (
        res.status().as_u16(),
        store.load(&id).await.unwrap().is_some(),
    )
}

#[tokio::test]
async fn refresh_with_html_502_from_a_proxy_is_503_and_keeps_session() {
    let (status, kept) = refresh_while_keycloak_fails(|k| k.fail_tokens_with_html(502)).await;
    assert_eq!(status, 503);
    assert!(kept, "an outage must not log users out");
}

#[tokio::test]
async fn refresh_with_keycloak_server_error_is_503_and_keeps_session() {
    let (status, kept) =
        refresh_while_keycloak_fails(|k| k.fail_tokens_with_error(500, "server_error")).await;
    assert_eq!(status, 503);
    assert!(kept, "an outage must not log users out");
}

#[tokio::test]
async fn refresh_with_invalid_grant_still_ends_the_session() {
    let (status, kept) = refresh_while_keycloak_fails(|k| k.refuse_tokens(400)).await;
    assert_eq!(status, 200, "/auth/me then answers that nobody is logged in");
    assert!(!kept);
}

#[tokio::test]
async fn callback_with_html_502_from_a_proxy_is_503() {
    let fake = FakeKeycloak::start().await;
    let (url, _) = start_app(&fake.issuer).await;
    let (cookie, state, _nonce) = begin_login(&url).await;
    fake.fail_tokens_with_html(502);
    let res = reqwest::Client::new()
        .get(format!("{url}/auth/callback?code=c&state={state}"))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 503);
}
