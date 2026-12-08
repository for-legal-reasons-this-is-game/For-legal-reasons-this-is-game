//! Talks to Keycloak: builds the login URL, exchanges the code for tokens, refreshes tokens and
//! builds the logout URL.
//!
//! Keycloak's settings, including its signing keys, are fetched on first use, not at startup, so
//! the backend starts (and serves its public routes) even when Keycloak is down. They are
//! fetched again every [`DISCOVERY_TTL`], and at once when an ID token fails its signature check,
//! so a Keycloak key rotation never needs a backend restart.

use axum::http::StatusCode;
use base64::Engine as _;
use openidconnect::ClaimsVerificationError;
use openidconnect::core::{
    CoreAuthDisplay, CoreClaimName, CoreClaimType, CoreClient, CoreClientAuthMethod,
    CoreErrorResponseType, CoreGrantType, CoreJsonWebKey, CoreJweContentEncryptionAlgorithm,
    CoreJweKeyManagementAlgorithm, CoreResponseMode, CoreResponseType, CoreSubjectIdentifierType,
    CoreTokenResponse,
};
use openidconnect::url::Url;
use openidconnect::{
    AdditionalProviderMetadata, AuthenticationFlow, AuthorizationCode, ClientId, ClientSecret,
    CsrfToken, EndpointMaybeSet, EndpointNotSet, EndpointSet, IssuerUrl, Nonce,
    OAuth2TokenResponse, PkceCodeChallenge, PkceCodeVerifier, ProviderMetadata, RedirectUrl,
    RefreshToken, RequestTokenError, Scope, StandardErrorResponse, TokenResponse, reqwest,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

use super::config::AuthConfig;
use super::policy::{Role, is_house, role_from_realm_roles};
use super::session::{PreLogin, unix_now};

/// Lifetime assumed for an access token when Keycloak does not say, in seconds.
const DEFAULT_ACCESS_LIFETIME_SECS: i64 = 300;
/// How long Keycloak's fetched settings and keys are used before being fetched again.
const DISCOVERY_TTL: Duration = Duration::from_secs(600);

/// The one Keycloak setting the standard OIDC types do not cover: where to send the user to end
/// their Keycloak session.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct KeycloakMetadata {
    pub end_session_endpoint: Option<String>,
}
impl AdditionalProviderMetadata for KeycloakMetadata {}

/// Keycloak's discovery document, including [`KeycloakMetadata`].
pub type KcProviderMetadata = ProviderMetadata<
    KeycloakMetadata,
    CoreAuthDisplay,
    CoreClientAuthMethod,
    CoreClaimName,
    CoreClaimType,
    CoreGrantType,
    CoreJweContentEncryptionAlgorithm,
    CoreJweKeyManagementAlgorithm,
    CoreJsonWebKey,
    CoreResponseMode,
    CoreResponseType,
    CoreSubjectIdentifierType,
>;

/// The OIDC client once Keycloak's endpoints are known.
type KcClient = CoreClient<
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

/// What the backend learns from a successful login or refresh.
#[derive(Clone, Debug)]
pub struct Tokens {
    /// Keycloak's stable user ID (the `sub` claim).
    pub sub: String,
    pub username: String,
    pub role: Role,
    /// See [`is_house`].
    pub is_house: bool,
    pub refresh_token: String,
    /// Unix seconds at which the access token expires.
    pub access_expires_at: i64,
}

/// The client plus the logout endpoint, fetched together from Keycloak.
struct Discovered {
    client: KcClient,
    end_session: Option<Url>,
    fetched_at: Instant,
}

/// Why an ID token was not accepted. A bad signature is told apart because it can simply mean
/// that Keycloak rotated its keys, which is worth one retry with fresh keys.
enum VerifyError {
    Signature,
    Rejected(StatusCode),
}

impl From<VerifyError> for StatusCode {
    /// A bad signature and any other rejection both end the login with 401, unless the rejection
    /// carries its own status.
    fn from(e: VerifyError) -> Self {
        match e {
            VerifyError::Signature => StatusCode::UNAUTHORIZED,
            VerifyError::Rejected(code) => code,
        }
    }
}

/// Keycloak access for the backend. Cheap to share; Keycloak's settings are fetched on first use
/// and refreshed as described at the top of this file.
pub struct OidcService {
    cfg: Arc<AuthConfig>,
    http: reqwest::Client,
    discovered: RwLock<Option<Arc<Discovered>>>,
}

impl OidcService {
    /// Creates the service. Makes no network call.
    pub fn new(cfg: Arc<AuthConfig>) -> Self {
        let mut builder = reqwest::ClientBuilder::new()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10));
        // this client has its own built-in CA list and ignores SSL_CERT_FILE, so a private CA
        // (for example minikube's) has to be added here
        if let Some(path) = &cfg.ca_file {
            let pem = std::fs::read(path)
                .unwrap_or_else(|e| panic!("OIDC_CA_FILE {path} could not be read: {e}"));
            let cert = reqwest::Certificate::from_pem(&pem)
                .unwrap_or_else(|e| panic!("OIDC_CA_FILE {path} is not a PEM certificate: {e}"));
            builder = builder.add_root_certificate(cert);
        }
        let http = builder
            .build()
            .expect("failed to build the HTTP client for Keycloak");
        Self {
            cfg,
            http,
            discovered: RwLock::new(None),
        }
    }

    /// Creates a service that already has Keycloak's metadata, so tests need no network.
    #[cfg(test)]
    fn from_metadata(cfg: Arc<AuthConfig>, metadata: KcProviderMetadata) -> Self {
        let svc = Self::new(cfg);
        let d = discovered_from(&svc.cfg, metadata).expect("valid test metadata");
        *svc.discovered.try_write().expect("fresh lock") = Some(Arc::new(d));
        svc
    }

    /// Returns Keycloak's client and endpoints.
    ///
    /// Uses the copy fetched less than [`DISCOVERY_TTL`] ago; otherwise fetches a new one. If that
    /// fetch fails, an older copy is still used, so a short Keycloak outage does not stop
    /// requests. Returns 503 when there is no copy at all and Keycloak cannot be reached.
    async fn discovered(&self) -> Result<Arc<Discovered>, StatusCode> {
        let cached = self.discovered.read().await.clone();
        if let Some(d) = &cached
            && d.fetched_at.elapsed() < DISCOVERY_TTL
        {
            return Ok(d.clone());
        }
        match self.fetch_discovery().await {
            Ok(fresh) => Ok(fresh),
            Err(code) => cached.ok_or(code),
        }
    }

    /// Fetches Keycloak's settings and keys now, stores them as the current copy and returns
    /// them. Returns 503 if Keycloak cannot be reached.
    async fn fetch_discovery(&self) -> Result<Arc<Discovered>, StatusCode> {
        let issuer = IssuerUrl::new(self.cfg.issuer_url.clone()).map_err(|e| {
            println!("AUTH: invalid OIDC_ISSUER_URL: {e}");
            StatusCode::SERVICE_UNAVAILABLE
        })?;
        let metadata = KcProviderMetadata::discover_async(issuer, &self.http)
            .await
            .map_err(|e| {
                println!("AUTH: Keycloak discovery failed: {e}");
                StatusCode::SERVICE_UNAVAILABLE
            })?;
        let fresh = Arc::new(discovered_from(&self.cfg, metadata)?);
        *self.discovered.write().await = Some(fresh.clone());
        Ok(fresh)
    }

    /// Turns a token response into [`Tokens`] with the current keys. If the ID token's signature
    /// is not recognised, fetches Keycloak's keys again and tries once more, because Keycloak may
    /// have rotated them since they were last fetched.
    async fn verify_tokens(
        &self,
        d: &Discovered,
        response: &CoreTokenResponse,
        nonce: Option<&Nonce>,
        old_refresh: Option<&str>,
    ) -> Result<Tokens, StatusCode> {
        match tokens_from(&d.client, response, nonce, old_refresh) {
            Err(VerifyError::Signature) => {
                println!("AUTH: unknown ID token signature, fetching Keycloak's keys again");
                let fresh = self.fetch_discovery().await?;
                tokens_from(&fresh.client, response, nonce, old_refresh).map_err(StatusCode::from)
            }
            other => other.map_err(StatusCode::from),
        }
    }

    /// Starts a login. Returns the Keycloak URL to send the browser to, and the values
    /// (`state`, `nonce`, PKCE verifier) that must be saved until the callback. Returns 503 if
    /// Keycloak is unreachable.
    pub async fn start_login(&self) -> Result<(Url, PreLogin), StatusCode> {
        let d = self.discovered().await?;
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state, nonce) = d
            .client
            .authorize_url(
                AuthenticationFlow::<CoreResponseType>::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("openid".to_string()))
            .set_pkce_challenge(challenge)
            .url();
        let pre = PreLogin {
            state: state.secret().clone(),
            nonce: nonce.secret().clone(),
            pkce_verifier: verifier.secret().clone(),
        };
        Ok((url, pre))
    }

    /// Finishes a login: swaps `code` (with the saved PKCE verifier) for tokens and verifies the
    /// ID token, including the saved nonce. Returns 401 if Keycloak rejects the code or the ID
    /// token is invalid, and 503 if Keycloak cannot answer (unreachable, or an error page or 5xx).
    pub async fn finish_login(&self, code: &str, pre: &PreLogin) -> Result<Tokens, StatusCode> {
        let d = self.discovered().await?;
        let response = d
            .client
            .exchange_code(AuthorizationCode::new(code.to_string()))
            .map_err(config_error)?
            .set_pkce_verifier(PkceCodeVerifier::new(pre.pkce_verifier.clone()))
            .request_async(&self.http)
            .await
            .map_err(token_error)?;
        let nonce = Nonce::new(pre.nonce.clone());
        self.verify_tokens(&d, &response, Some(&nonce), None).await
    }

    /// Gets fresh tokens with a refresh token. The role is re-read, so role changes in Keycloak
    /// apply. Returns 401 if Keycloak refuses (revoked, disabled user, expired) and 503 if it
    /// cannot answer (unreachable, or an error page or 5xx).
    pub async fn refresh(&self, refresh_token: &str) -> Result<Tokens, StatusCode> {
        let d = self.discovered().await?;
        let token = RefreshToken::new(refresh_token.to_string());
        let response = d
            .client
            .exchange_refresh_token(&token)
            .map_err(config_error)?
            .request_async(&self.http)
            .await
            .map_err(token_error)?;
        self.verify_tokens(&d, &response, None, Some(refresh_token))
            .await
    }

    /// Ends the user's Keycloak session from the backend, by sending Keycloak the session's
    /// refresh token together with the client's credentials. This keeps every token away from the
    /// browser, which a redirect to Keycloak's logout page (with an `id_token_hint`) would not.
    /// Returns 503 if Keycloak is unreachable, has no logout endpoint, or does not accept it.
    pub async fn end_session(&self, refresh_token: &str) -> Result<(), StatusCode> {
        let d = self.discovered().await?;
        let url = d
            .end_session
            .clone()
            .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        let response = self
            .http
            .post(url)
            .form(&[
                ("client_id", self.cfg.client_id.as_str()),
                ("client_secret", self.cfg.client_secret.as_str()),
                ("refresh_token", refresh_token),
            ])
            .send()
            .await
            .map_err(|e| {
                println!("AUTH: could not reach Keycloak's logout endpoint: {e}");
                StatusCode::SERVICE_UNAVAILABLE
            })?;
        if response.status().is_success() {
            Ok(())
        } else {
            println!(
                "AUTH: Keycloak's logout endpoint answered {}",
                response.status()
            );
            Err(StatusCode::SERVICE_UNAVAILABLE)
        }
    }
}

/// Builds the client and logout URL from Keycloak's metadata. Returns 500 if the configured
/// redirect URL is not a valid URL.
fn discovered_from(
    cfg: &AuthConfig,
    metadata: KcProviderMetadata,
) -> Result<Discovered, StatusCode> {
    let end_session = metadata
        .additional_metadata()
        .end_session_endpoint
        .as_deref()
        .and_then(|u| Url::parse(u).ok());
    let redirect = RedirectUrl::new(cfg.redirect_url.clone()).map_err(|e| {
        println!("AUTH: invalid OIDC_REDIRECT_URL: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let client = CoreClient::from_provider_metadata(
        metadata,
        ClientId::new(cfg.client_id.clone()),
        Some(ClientSecret::new(cfg.client_secret.clone())),
    )
    .set_redirect_uri(redirect);
    Ok(Discovered {
        client,
        end_session,
        fetched_at: Instant::now(),
    })
}

/// Turns a token response into [`Tokens`].
///
/// Verifies the ID token (signature, issuer, audience, expiry) and, when `nonce` is given, its
/// nonce. `old_refresh` is kept when Keycloak does not send a new refresh token. Fails with
/// [`VerifyError::Signature`] when the signature is not recognised, and otherwise with a 401 if the
/// ID token is missing or invalid or no refresh token is available.
fn tokens_from(
    client: &KcClient,
    response: &CoreTokenResponse,
    nonce: Option<&Nonce>,
    old_refresh: Option<&str>,
) -> Result<Tokens, VerifyError> {
    let id_token = response.id_token().ok_or_else(|| {
        println!("AUTH: token response had no ID token");
        VerifyError::Rejected(StatusCode::UNAUTHORIZED)
    })?;
    let verifier = client.id_token_verifier();
    let claims = match nonce {
        Some(n) => id_token.claims(&verifier, n),
        None => id_token.claims(&verifier, |_: Option<&Nonce>| Ok(())),
    }
    .map_err(|e| {
        println!("AUTH: ID token rejected: {e}");
        match e {
            ClaimsVerificationError::SignatureVerification(_) => VerifyError::Signature,
            _ => VerifyError::Rejected(StatusCode::UNAUTHORIZED),
        }
    })?;
    let sub = claims.subject().as_str().to_string();
    let username = claims
        .preferred_username()
        .map(|u| u.as_str().to_string())
        .unwrap_or_else(|| sub.clone());
    let roles = realm_roles_from_jwt(response.access_token().secret());
    let refresh_token = response
        .refresh_token()
        .map(|t| t.secret().clone())
        .or_else(|| old_refresh.map(str::to_string))
        .ok_or(VerifyError::Rejected(StatusCode::UNAUTHORIZED))?;
    let lifetime = response
        .expires_in()
        .map(|d| d.as_secs() as i64)
        .unwrap_or(DEFAULT_ACCESS_LIFETIME_SECS);
    Ok(Tokens {
        sub,
        username,
        role: role_from_realm_roles(&roles),
        is_house: is_house(&roles),
        refresh_token,
        access_expires_at: unix_now() + lifetime,
    })
}

/// Maps a failed token request to a status.
///
/// Only a refusal that Keycloak means (`invalid_grant`, `invalid_client`, `unauthorized_client`:
/// the code or refresh token is bad, revoked or expired) gives 401. Everything else is treated as
/// an outage and gives 503: no connection, an HTML error page from a proxy in front of Keycloak,
/// or Keycloak's own 5xx. A 503 must never end a user's session.
fn token_error<RE>(
    e: RequestTokenError<RE, StandardErrorResponse<CoreErrorResponseType>>,
) -> StatusCode
where
    RE: std::error::Error + 'static,
{
    println!("AUTH: token request failed: {e}");
    match &e {
        RequestTokenError::ServerResponse(r)
            if matches!(
                r.error(),
                CoreErrorResponseType::InvalidGrant
                    | CoreErrorResponseType::InvalidClient
                    | CoreErrorResponseType::UnauthorizedClient
            ) =>
        {
            StatusCode::UNAUTHORIZED
        }
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

/// Maps a client configuration error (no token endpoint advertised) to 503.
fn config_error(e: openidconnect::ConfigurationError) -> StatusCode {
    println!("AUTH: Keycloak client misconfigured: {e}");
    StatusCode::SERVICE_UNAVAILABLE
}

/// Reads `realm_access.roles` from the payload of a JWT. Returns an empty list when the token is
/// malformed or has no roles.
///
/// The signature is not checked, because this is only called on the access token that Keycloak
/// just returned to the backend over the back channel, never on a token from the browser.
pub fn realm_roles_from_jwt(jwt: &str) -> Vec<String> {
    let payload = match jwt.split('.').nth(1) {
        Some(p) => p,
        None => return Vec::new(),
    };
    let bytes = match base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload) {
        Ok(b) => b,
        Err(_) => return Vec::new(),
    };
    let json: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    json["realm_access"]["roles"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| r.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidconnect::core::{
        CoreJsonWebKeySet, CoreJwsSigningAlgorithm, CoreResponseType, CoreSubjectIdentifierType,
    };
    use openidconnect::{AuthUrl, IssuerUrl, JsonWebKeySetUrl, ResponseTypes, TokenUrl};
    use std::sync::Arc;

    /// A config pointing at a fake Keycloak.
    fn cfg(issuer: &str) -> Arc<AuthConfig> {
        Arc::new(AuthConfig {
            issuer_url: issuer.into(),
            client_id: "trading-app".into(),
            client_secret: "secret".into(),
            redirect_url: "http://localhost:3000/api/v1/auth/callback".into(),
            frontend_url: "http://localhost:3000/".into(),
            allowed_origin: "http://localhost:3000".into(),
            cookie_secure: false,
            session_idle: std::time::Duration::from_secs(1800),
            session_max: std::time::Duration::from_secs(28800),
            ca_file: None,
        })
    }

    /// Provider metadata built by hand, so no network is needed.
    fn metadata() -> KcProviderMetadata {
        KcProviderMetadata::new(
            IssuerUrl::new("http://kc/realms/e2e".into()).unwrap(),
            AuthUrl::new("http://kc/realms/e2e/protocol/openid-connect/auth".into()).unwrap(),
            JsonWebKeySetUrl::new("http://kc/realms/e2e/protocol/openid-connect/certs".into())
                .unwrap(),
            vec![ResponseTypes::new(vec![CoreResponseType::Code])],
            vec![CoreSubjectIdentifierType::Public],
            vec![CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256],
            KeycloakMetadata {
                end_session_endpoint: Some(
                    "http://kc/realms/e2e/protocol/openid-connect/logout".into(),
                ),
            },
        )
        .set_token_endpoint(Some(
            TokenUrl::new("http://kc/realms/e2e/protocol/openid-connect/token".into()).unwrap(),
        ))
        .set_jwks(CoreJsonWebKeySet::new(vec![]))
    }

    /// A JWT-shaped string with `payload` as its (unsigned) body.
    fn jwt_with(payload: &str) -> String {
        let enc = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        format!("{}.{}.sig", enc.encode("{}"), enc.encode(payload))
    }

    #[test]
    fn roles_parsed_from_jwt_payload() {
        let jwt = jwt_with(r#"{"realm_access":{"roles":["admin","offline_access"]}}"#);
        assert_eq!(realm_roles_from_jwt(&jwt), vec!["admin", "offline_access"]);
    }

    #[test]
    fn malformed_jwt_gives_empty_roles() {
        assert!(realm_roles_from_jwt("not-a-jwt").is_empty());
        assert!(realm_roles_from_jwt("a.!!!.c").is_empty());
        assert!(realm_roles_from_jwt(&jwt_with("{}")).is_empty());
        assert!(
            realm_roles_from_jwt(&jwt_with(r#"{"realm_access":{"roles":"admin"}}"#)).is_empty()
        );
    }

    #[tokio::test]
    async fn start_login_url_has_pkce_state_nonce_and_redirect() {
        let svc = OidcService::from_metadata(cfg("http://kc/realms/e2e"), metadata());
        let (url, pre) = svc.start_login().await.unwrap();
        let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["state"], pre.state);
        assert_eq!(q["nonce"], pre.nonce);
        assert_eq!(
            q["redirect_uri"],
            "http://localhost:3000/api/v1/auth/callback"
        );
        assert_eq!(q["client_id"], "trading-app");
        assert_eq!(q["response_type"], "code");
        assert!(
            q["scope"].split(' ').any(|s| s == "openid"),
            "{}",
            q["scope"]
        );
        assert!(!pre.pkce_verifier.is_empty());
    }

    #[tokio::test]
    async fn discovery_failure_gives_503() {
        let svc = OidcService::new(cfg("http://127.0.0.1:9/realms/none"));
        let err = svc.start_login().await.err().unwrap();
        assert_eq!(err, axum::http::StatusCode::SERVICE_UNAVAILABLE);
    }
}
