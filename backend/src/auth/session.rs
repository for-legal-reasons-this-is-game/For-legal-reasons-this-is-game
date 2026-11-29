//! What a login session holds, how it is saved and read, and how it is set up as a cookie.
//!
//! The browser only gets the session ID. Everything below lives server-side, in Redis.

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tower_sessions::cookie::{SameSite, time};
use tower_sessions::{Expiry, Session, SessionManagerLayer, SessionStore};
use tower_sessions_redis_store::{
    RedisStore,
    fred::prelude::{ClientLike, Config, Pool},
};
use uuid::Uuid;

use super::config::AuthConfig;
use super::policy::Role;

/// Session key under which a logged-in user's [`SessionData`] is stored. Test helpers write the
/// same key.
pub const SESSION_KEY: &str = "auth";
/// Session key for the temporary [`PreLogin`] values held between `/auth/login` and
/// `/auth/callback`.
const PRE_LOGIN_KEY: &str = "pre_login";
/// A token this close to expiring (in seconds) is refreshed before the request continues.
const REFRESH_MARGIN_SECS: i64 = 30;

/// Everything stored for a logged-in session. Times are Unix seconds.
///
/// Neither the Keycloak access token nor the ID token is kept: the backend never calls another API
/// with them, and logout needs only the refresh token.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionData {
    pub user_id: Uuid,
    pub user_name: String,
    pub role: Role,
    pub refresh_token: String,
    /// When the current Keycloak access token expires.
    pub access_expires_at: i64,
    /// When the user logged in. Used for the absolute session limit.
    pub started_at: i64,
}

/// Values created at `/auth/login` that `/auth/callback` needs to finish the login safely.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreLogin {
    pub state: String,
    pub nonce: String,
    pub pkce_verifier: String,
}

/// Returns the current time as Unix seconds.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Returns true when the access token expires within 30 seconds of `now` (or already has).
pub fn needs_refresh(access_expires_at: i64, now: i64) -> bool {
    access_expires_at - now <= REFRESH_MARGIN_SECS
}

/// Returns true when a session that started at `started_at` has lived `max` or longer at `now`.
pub fn absolute_expired(started_at: i64, now: i64, max: Duration) -> bool {
    now - started_at >= max.as_secs() as i64
}

/// Logs a session-store failure and turns it into a 500.
fn store_error(e: impl std::fmt::Display) -> StatusCode {
    println!("AUTH: session store error: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

/// Reads the logged-in data from the session. Returns `None` when nobody is logged in, or 500 if
/// the store fails.
pub async fn load(session: &Session) -> Result<Option<SessionData>, StatusCode> {
    session.get(SESSION_KEY).await.map_err(store_error)
}

/// Saves the logged-in data into the session. Returns 500 if the store fails.
pub async fn store(session: &Session, data: &SessionData) -> Result<(), StatusCode> {
    session.insert(SESSION_KEY, data).await.map_err(store_error)
}

/// Saves the login-in-progress values into the session. Returns 500 if the store fails.
pub async fn save_pre_login(session: &Session, p: &PreLogin) -> Result<(), StatusCode> {
    session.insert(PRE_LOGIN_KEY, p).await.map_err(store_error)
}

/// Reads and removes the login-in-progress values, so a callback can only be used once. Returns
/// `None` if there are none, or 500 if the store fails.
pub async fn take_pre_login(session: &Session) -> Result<Option<PreLogin>, StatusCode> {
    session.remove(PRE_LOGIN_KEY).await.map_err(store_error)
}

/// Builds the session middleware: cookie `session`, `HttpOnly`, `SameSite=Lax`, path `/`,
/// `Secure` as configured, and an idle timeout of `cfg.session_idle`.
pub fn session_layer<S: SessionStore + Clone>(
    cfg: &AuthConfig,
    session_store: S,
) -> SessionManagerLayer<S> {
    SessionManagerLayer::new(session_store)
        .with_name("session")
        .with_http_only(true)
        .with_same_site(SameSite::Lax)
        .with_path("/")
        .with_secure(cfg.cookie_secure)
        .with_expiry(Expiry::OnInactivity(time::Duration::seconds(
            cfg.session_idle.as_secs() as i64,
        )))
}

/// Connects to Redis with `fred` and returns the session store. Fails with a message if the URL
/// is invalid or Redis cannot be reached.
pub async fn connect_session_store(redis_url: &str) -> Result<RedisStore<Pool>, String> {
    let config = Config::from_url(redis_url).map_err(|e| format!("invalid REDIS_URL: {e}"))?;
    let pool = Pool::new(config, None, None, None, 6).map_err(|e| format!("redis pool: {e}"))?;
    pool.connect();
    pool.wait_for_connect()
        .await
        .map_err(|e| format!("session redis: {e}"))?;
    Ok(RedisStore::new(pool))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;
    use tower_sessions::{MemoryStore, Session};

    /// An empty session backed by an in-memory store.
    fn fresh() -> Session {
        Session::new(None, Arc::new(MemoryStore::default()), None)
    }

    /// A logged-in session record with fixed values, for round-trip tests.
    fn data() -> SessionData {
        SessionData {
            user_id: Uuid::from_u128(7),
            user_name: "alice".into(),
            role: Role::Admin,
            refresh_token: "r".into(),
            access_expires_at: 1_000,
            started_at: 500,
        }
    }

    #[test]
    fn needs_refresh_true_within_30s() {
        assert!(needs_refresh(1_000, 971));
        assert!(needs_refresh(1_000, 1_000));
        assert!(needs_refresh(1_000, 2_000));
    }

    #[test]
    fn needs_refresh_false_when_far() {
        assert!(!needs_refresh(1_000, 900));
    }

    #[test]
    fn absolute_expired_after_max() {
        assert!(absolute_expired(0, 3_600, Duration::from_secs(3_600)));
        assert!(absolute_expired(0, 4_000, Duration::from_secs(3_600)));
    }

    #[test]
    fn absolute_not_expired_before_max() {
        assert!(!absolute_expired(0, 3_599, Duration::from_secs(3_600)));
    }

    #[tokio::test]
    async fn session_data_round_trips() {
        let s = fresh();
        store(&s, &data()).await.unwrap();
        let back = load(&s).await.unwrap().unwrap();
        assert_eq!(back.user_id, Uuid::from_u128(7));
        assert_eq!(back.user_name, "alice");
        assert_eq!(back.role, Role::Admin);
        assert_eq!(back.access_expires_at, 1_000);
    }

    #[tokio::test]
    async fn take_pre_login_removes_it() {
        let s = fresh();
        let p = PreLogin {
            state: "s".into(),
            nonce: "n".into(),
            pkce_verifier: "v".into(),
        };
        save_pre_login(&s, &p).await.unwrap();
        let first = take_pre_login(&s).await.unwrap().unwrap();
        assert_eq!(first.state, "s");
        assert!(take_pre_login(&s).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn load_on_empty_session_is_none() {
        assert!(load(&fresh()).await.unwrap().is_none());
    }
}
