//! Login with Keycloak: the backend is the OIDC client and keeps tokens server-side.

pub mod config;
pub mod extract;
pub mod handlers;
pub mod oidc;
pub mod policy;
pub mod session;
pub mod users;

use std::sync::Arc;

use config::AuthConfig;
use oidc::OidcService;

/// Everything the auth code needs at request time. Shared through `AppState`.
pub struct AuthState {
    pub config: Arc<AuthConfig>,
    pub oidc: OidcService,
}

impl AuthState {
    /// Builds the auth state from the config. Makes no network call; Keycloak is contacted on
    /// first use.
    pub fn new(config: AuthConfig) -> Self {
        let config = Arc::new(config);
        let oidc = OidcService::new(config.clone());
        Self { config, oidc }
    }
}
