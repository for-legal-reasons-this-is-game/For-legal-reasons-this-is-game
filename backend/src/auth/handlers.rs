//! The `/auth/*` endpoints: login, callback, logout and "who am I".

use axum::{
    Json, Router,
    extract::{FromRef, Query, State},
    http::StatusCode,
    response::Redirect,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::sync::Arc;
use tower_sessions::Session;
use ts_rs::TS;
use uuid::Uuid;

use super::AuthState;
use super::policy::{AuthUser, Role};
use super::session::{self, SessionData, unix_now};
use super::users::upsert_user;

/// The logged-in user, as returned by `GET /auth/me`.
#[derive(Serialize, TS)]
#[ts(export)]
pub struct Me {
    pub user_id: Uuid,
    pub user_name: String,
    pub role: Role,
}

/// Query string Keycloak sends to `/auth/callback`: `code` and `state` on success, `error` when
/// the user or Keycloak aborted the login.
#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// Builds the `/auth/*` routes. Mount them under `/api/v1/auth`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<AuthState>: FromRef<S>,
    PgPool: FromRef<S>,
{
    Router::new()
        .route("/login", get(login))
        .route("/callback", get(callback))
        .route("/logout", post(logout))
        .route("/me", get(me))
}

/// `GET /auth/login`: starts a login. Saves the one-time login values in the session and
/// redirects the browser to Keycloak. Returns 503 if Keycloak is unreachable.
async fn login(
    State(auth): State<Arc<AuthState>>,
    session: Session,
) -> Result<Redirect, StatusCode> {
    let (url, pre) = auth.oidc.start_login().await?;
    session::save_pre_login(&session, &pre).await?;
    Ok(Redirect::to(url.as_str()))
}

/// `GET /auth/callback`: where Keycloak sends the browser after login.
///
/// Checks the `state` against the saved one, swaps the code for tokens, finds or creates the
/// user, starts a fresh session ID and stores the login. Then redirects to the frontend.
/// Returns 400 for a missing or mismatched `state` (or no login in progress), 401 if Keycloak
/// refuses the code, 503 if it is unreachable. If Keycloak reports an `error`, the browser is
/// sent back to the frontend with no session created.
async fn callback(
    State(auth): State<Arc<AuthState>>,
    State(pool): State<PgPool>,
    session: Session,
    Query(query): Query<CallbackQuery>,
) -> Result<Redirect, StatusCode> {
    let pre = session::take_pre_login(&session).await?;
    if query.error.is_some() {
        return Ok(Redirect::to(&auth.config.frontend_url));
    }
    let pre = pre.ok_or(StatusCode::BAD_REQUEST)?;
    let (code, state) = match (query.code, query.state) {
        (Some(code), Some(state)) => (code, state),
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    if state != pre.state {
        return Err(StatusCode::BAD_REQUEST);
    }

    let tokens = auth.oidc.finish_login(&code, &pre).await?;
    let user_id = upsert_user(&pool, &tokens.sub, &tokens.username, tokens.is_house)
        .await
        .map_err(|e| {
            println!("AUTH: could not save the user: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    session.cycle_id().await.map_err(|e| {
        println!("AUTH: could not rotate the session id: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let data = SessionData {
        user_id,
        user_name: tokens.username,
        role: tokens.role,
        refresh_token: tokens.refresh_token,
        access_expires_at: tokens.access_expires_at,
        started_at: unix_now(),
    };
    session::store(&session, &data).await?;
    Ok(Redirect::to(&auth.config.frontend_url))
}

/// `POST /auth/logout`: ends the Keycloak session from the backend, deletes the session here, and
/// answers 204 with no body. The session is deleted even if Keycloak cannot be reached or refuses,
/// so the user is always logged out of this app; the failure is only logged.
async fn logout(
    State(auth): State<Arc<AuthState>>,
    session: Session,
) -> Result<StatusCode, StatusCode> {
    if let Some(data) = session::load(&session).await?
        && let Err(code) = auth.oidc.end_session(&data.refresh_token).await
    {
        println!("AUTH: the Keycloak session was not ended ({code}); deleting ours anyway");
    }
    session.flush().await.map_err(|e| {
        println!("AUTH: could not delete session: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /auth/me`: returns the logged-in user, or `null` if nobody is logged in. "Nobody" is an
/// answer to this question, not an error: a 401 would show up in every visitor's browser console.
/// Other failures (the session store or Keycloak being down) keep their error status.
async fn me(user: Result<AuthUser, StatusCode>) -> Result<Json<Option<Me>>, StatusCode> {
    match user {
        Ok(user) => Ok(Json(Some(Me {
            user_id: user.user_id,
            user_name: user.user_name,
            role: user.role,
        }))),
        Err(StatusCode::UNAUTHORIZED) => Ok(Json(None)),
        Err(other) => Err(other),
    }
}
