//! How handlers learn who is calling: the [`AuthUser`] and [`AdminUser`] extractors, and the
//! `Origin` check that guards state-changing requests.

use axum::extract::{FromRef, FromRequestParts, Request, State};
use axum::http::{StatusCode, header, request::Parts};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::sync::Arc;
use tower_sessions::Session;

use super::AuthState;
use super::policy::{AuthUser, origin_allowed, require_admin};
use super::session::{self, SessionData, absolute_expired, needs_refresh, unix_now};

impl<S> FromRequestParts<S> for AuthUser
where
    Arc<AuthState>: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = StatusCode;

    /// Resolves the caller from the session cookie.
    ///
    /// Returns 401 when there is no session, it is older than the absolute limit, or Keycloak
    /// refuses to refresh it (the session is deleted in those last two cases). When the access
    /// token is about to expire it is refreshed first, which also picks up role changes. Returns
    /// 503 if that refresh cannot reach Keycloak; the session is kept.
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, StatusCode> {
        let auth = Arc::<AuthState>::from_ref(state);
        let session = Session::from_request_parts(parts, state)
            .await
            .map_err(|(code, msg)| {
                println!("AUTH: no session layer: {msg}");
                code
            })?;
        resolve_user(&auth, &session).await
    }
}

/// A caller who is logged in and has the `admin` role. Rejects with 401 or 403 otherwise.
pub struct AdminUser(pub AuthUser);

impl<S> FromRequestParts<S> for AdminUser
where
    Arc<AuthState>: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = StatusCode;

    /// Resolves the caller like [`AuthUser`], then returns 403 unless they are an admin.
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, StatusCode> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        require_admin(&user)?;
        Ok(AdminUser(user))
    }
}

/// Rejects POST, PATCH and DELETE requests whose `Origin` header is not the configured
/// `ALLOWED_ORIGIN` with 403, before any handler runs. Other methods pass.
pub async fn require_origin(
    State(auth): State<Arc<AuthState>>,
    request: Request,
    next: Next,
) -> Response {
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok());
    if origin_allowed(request.method(), origin, &auth.config.allowed_origin) {
        next.run(request).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    }
}

/// Turns the session into an [`AuthUser`], refreshing or ending the session as needed. See
/// [`AuthUser`]'s extractor for the status codes.
async fn resolve_user(auth: &AuthState, session: &Session) -> Result<AuthUser, StatusCode> {
    let data = session::load(session)
        .await?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let now = unix_now();
    if absolute_expired(data.started_at, now, auth.config.session_max) {
        destroy(session).await;
        return Err(StatusCode::UNAUTHORIZED);
    }
    let data = if needs_refresh(data.access_expires_at, now) {
        refresh_session(auth, session, data).await?
    } else {
        data
    };
    Ok(AuthUser {
        user_id: data.user_id,
        user_name: data.user_name,
        role: data.role,
    })
}

/// Refreshes the Keycloak tokens and saves them in the session. Returns the updated data.
///
/// When Keycloak refuses (revoked, disabled user), the session is deleted and the result is 401.
/// Any other failure, such as Keycloak being down, is returned as is and the session is kept.
async fn refresh_session(
    auth: &AuthState,
    session: &Session,
    data: SessionData,
) -> Result<SessionData, StatusCode> {
    match auth.oidc.refresh(&data.refresh_token).await {
        Ok(t) => {
            let updated = SessionData {
                role: t.role,
                refresh_token: t.refresh_token,
                access_expires_at: t.access_expires_at,
                ..data
            };
            session::store(session, &updated).await?;
            Ok(updated)
        }
        Err(StatusCode::UNAUTHORIZED) => {
            destroy(session).await;
            Err(StatusCode::UNAUTHORIZED)
        }
        Err(other) => Err(other),
    }
}

/// Deletes the session from the store. A store failure is logged and otherwise ignored, because
/// the caller is already being rejected.
async fn destroy(session: &Session) {
    if let Err(e) = session.flush().await {
        println!("AUTH: could not delete session: {e}");
    }
}
