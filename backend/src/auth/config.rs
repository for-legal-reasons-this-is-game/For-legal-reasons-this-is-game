use std::time::Duration;

/// Settings for the Keycloak login, read once at startup.
///
/// All fields are public so tests can build a value by hand.
#[derive(Clone, Debug)]
pub struct AuthConfig {
    /// Keycloak realm URL, e.g. `http://keycloak:8080/realms/e2e`. Used for OIDC discovery.
    pub issuer_url: String,
    pub client_id: String,
    pub client_secret: String,
    /// Browser-visible URL of the backend's `/auth/callback`; must match the Keycloak client.
    pub redirect_url: String,
    /// Where the browser is sent after login and logout.
    pub frontend_url: String,
    /// The only `Origin` accepted on POST, PATCH and DELETE.
    pub allowed_origin: String,
    /// Whether the session cookie is marked `Secure`. Defaults to true.
    pub cookie_secure: bool,
    /// Sessions end after this long without a request.
    pub session_idle: Duration,
    /// Sessions end this long after login, however active they are.
    pub session_max: Duration,
    /// Path of a PEM file with a CA certificate to trust for Keycloak's HTTPS, on top of the
    /// built-in ones. For a Keycloak whose certificate a private CA signed (minikube). `None`
    /// when `OIDC_CA_FILE` is not set.
    pub ca_file: Option<String>,
}

impl AuthConfig {
    /// Builds the config from a variable lookup function.
    ///
    /// Takes `get`, which returns the value of a variable or `None`. Returns the config, or an
    /// error message naming the first missing or unparsable variable.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let required = |name: &str| get(name).ok_or_else(|| format!("{name} must be set"));
        let number = |name: &str, default: u64| -> Result<u64, String> {
            match get(name) {
                None => Ok(default),
                Some(v) => v
                    .parse()
                    .map_err(|_| format!("{name} must be a whole number, got '{v}'")),
            }
        };
        let cookie_secure = match get("COOKIE_SECURE").as_deref() {
            None | Some("true") => true,
            Some("false") => false,
            Some(v) => {
                return Err(format!(
                    "COOKIE_SECURE must be 'true' or 'false', got '{v}'"
                ));
            }
        };
        Ok(Self {
            issuer_url: required("OIDC_ISSUER_URL")?,
            client_id: required("OIDC_CLIENT_ID")?,
            client_secret: required("OIDC_CLIENT_SECRET")?,
            redirect_url: required("OIDC_REDIRECT_URL")?,
            frontend_url: required("FRONTEND_URL")?,
            allowed_origin: required("ALLOWED_ORIGIN")?,
            cookie_secure,
            session_idle: Duration::from_secs(number("SESSION_IDLE_MINUTES", 30)? * 60),
            session_max: Duration::from_secs(number("SESSION_MAX_HOURS", 8)? * 3600),
            ca_file: get("OIDC_CA_FILE").filter(|v| !v.is_empty()),
        })
    }

    /// Builds the config from the process environment. Same result and errors as
    /// [`AuthConfig::from_lookup`].
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A lookup table holding every required variable and no optional one.
    fn required() -> HashMap<&'static str, &'static str> {
        HashMap::from([
            ("OIDC_ISSUER_URL", "http://kc/realms/e2e"),
            ("OIDC_CLIENT_ID", "trading-app"),
            ("OIDC_CLIENT_SECRET", "secret"),
            ("OIDC_REDIRECT_URL", "http://localhost/api/v1/auth/callback"),
            ("FRONTEND_URL", "http://localhost/"),
            ("ALLOWED_ORIGIN", "http://localhost"),
        ])
    }

    /// Parses `map` as if it were the process environment.
    fn parse(map: &HashMap<&str, &str>) -> Result<AuthConfig, String> {
        AuthConfig::from_lookup(|k| map.get(k).map(|v| v.to_string()))
    }

    #[test]
    fn defaults_apply_when_optional_vars_missing() {
        let cfg = parse(&required()).unwrap();
        assert!(cfg.cookie_secure);
        assert_eq!(cfg.session_idle, std::time::Duration::from_secs(30 * 60));
        assert_eq!(cfg.session_max, std::time::Duration::from_secs(8 * 3600));
        assert_eq!(cfg.ca_file, None);
    }

    #[test]
    fn ca_file_is_read_when_set() {
        let mut m = required();
        m.insert("OIDC_CA_FILE", "/etc/local-ca/ca.crt");
        assert_eq!(
            parse(&m).unwrap().ca_file.as_deref(),
            Some("/etc/local-ca/ca.crt")
        );
        m.insert("OIDC_CA_FILE", "");
        assert_eq!(parse(&m).unwrap().ca_file, None);
    }

    #[test]
    fn missing_required_var_names_it_in_the_error() {
        let mut m = required();
        m.remove("OIDC_CLIENT_SECRET");
        let err = parse(&m).err().unwrap();
        assert!(err.contains("OIDC_CLIENT_SECRET"), "{err}");
    }

    #[test]
    fn cookie_secure_false_is_parsed() {
        let mut m = required();
        m.insert("COOKIE_SECURE", "false");
        assert!(!parse(&m).unwrap().cookie_secure);
    }

    #[test]
    fn bad_number_is_rejected() {
        let mut m = required();
        m.insert("SESSION_IDLE_MINUTES", "abc");
        let err = parse(&m).err().unwrap();
        assert!(err.contains("SESSION_IDLE_MINUTES"), "{err}");
    }

    #[test]
    fn bad_bool_is_rejected() {
        let mut m = required();
        m.insert("COOKIE_SECURE", "maybe");
        let err = parse(&m).err().unwrap();
        assert!(err.contains("COOKIE_SECURE"), "{err}");
    }
}
