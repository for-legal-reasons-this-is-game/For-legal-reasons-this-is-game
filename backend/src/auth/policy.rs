//! Pure permission rules: who the caller is, what they may touch, and which `Origin` is accepted.
//! Nothing here does I/O, so every rule is covered by plain unit tests.

use axum::http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

/// What a logged-in user is allowed to do. Comes from the Keycloak realm roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Admin,
}

/// The logged-in caller, as resolved from the session.
#[derive(Clone, Debug)]
pub struct AuthUser {
    pub user_id: Uuid,
    pub user_name: String,
    pub role: Role,
}

/// Maps Keycloak realm roles to a [`Role`]: `Admin` if the list contains `"admin"`, otherwise
/// `User`.
pub fn role_from_realm_roles(roles: &[String]) -> Role {
    if roles.iter().any(|r| r == "admin") {
        Role::Admin
    } else {
        Role::User
    }
}

/// Whether the user is part of the house (admins, or the `house` realm role). The house is not a
/// player, so the leaderboard leaves it out.
pub fn is_house(roles: &[String]) -> bool {
    roles.iter().any(|r| r == "admin" || r == "house")
}

/// Decides whether a request passes the CSRF `Origin` check.
///
/// GET, HEAD and OPTIONS always pass. Any other method passes only when `origin` is present and
/// equal to `allowed`.
pub fn origin_allowed(method: &Method, origin: Option<&str>, allowed: &str) -> bool {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return true;
    }
    origin == Some(allowed)
}

/// Checks a `user_id` taken from the URL path against the caller.
///
/// The caller passes for their own id. An admin also passes for other ids when `write` is false.
/// Everyone else gets 403.
pub fn check_user_path(who: &AuthUser, path_user: Uuid, write: bool) -> Result<(), StatusCode> {
    if allowed_on(who, path_user, write) {
        Ok(())
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

/// Checks ownership of an account or order whose owner was looked up in the database.
///
/// Same rule as [`check_user_path`], but a failure returns 404 so the caller cannot learn that
/// someone else's resource exists.
pub fn check_owner(who: &AuthUser, owner: Uuid, write: bool) -> Result<(), StatusCode> {
    if allowed_on(who, owner, write) {
        Ok(())
    } else {
        Err(StatusCode::NOT_FOUND)
    }
}

/// Returns 403 unless the caller is an admin.
pub fn require_admin(who: &AuthUser) -> Result<(), StatusCode> {
    if who.role == Role::Admin {
        Ok(())
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

/// Shared rule: the owner is always allowed; an admin is allowed on someone else's data only for
/// reads.
fn allowed_on(who: &AuthUser, owner: Uuid, write: bool) -> bool {
    who.user_id == owner || (who.role == Role::Admin && !write)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;

    /// A regular user whose id is `id`.
    fn user(id: u128) -> AuthUser {
        AuthUser {
            user_id: Uuid::from_u128(id),
            user_name: "u".into(),
            role: Role::User,
        }
    }

    /// An admin whose id is `id`.
    fn admin(id: u128) -> AuthUser {
        AuthUser {
            role: Role::Admin,
            ..user(id)
        }
    }

    #[test]
    fn admin_role_detected() {
        let roles = vec!["offline_access".to_string(), "admin".to_string()];
        assert_eq!(role_from_realm_roles(&roles), Role::Admin);
    }

    #[test]
    fn no_roles_means_user() {
        assert_eq!(role_from_realm_roles(&[]), Role::User);
        assert_eq!(role_from_realm_roles(&["user".to_string()]), Role::User);
    }

    #[test]
    fn admins_and_the_house_role_are_house() {
        let roles = |r: &[&str]| r.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(is_house(&roles(&["admin"])));
        assert!(is_house(&roles(&["user", "house"])));
        assert!(!is_house(&roles(&["user"])));
        assert!(!is_house(&[]));
    }

    #[test]
    fn get_without_origin_allowed() {
        assert!(origin_allowed(&Method::GET, None, "http://a"));
    }

    #[test]
    fn post_without_origin_rejected() {
        assert!(!origin_allowed(&Method::POST, None, "http://a"));
    }

    #[test]
    fn post_with_wrong_origin_rejected() {
        assert!(!origin_allowed(
            &Method::POST,
            Some("http://evil"),
            "http://a"
        ));
    }

    #[test]
    fn post_with_matching_origin_allowed() {
        assert!(origin_allowed(&Method::POST, Some("http://a"), "http://a"));
    }

    #[test]
    fn delete_needs_origin() {
        assert!(!origin_allowed(&Method::DELETE, None, "http://a"));
        assert!(!origin_allowed(&Method::PATCH, None, "http://a"));
    }

    #[test]
    fn owner_may_write() {
        assert_eq!(check_user_path(&user(1), Uuid::from_u128(1), true), Ok(()));
    }

    #[test]
    fn other_user_write_is_403() {
        assert_eq!(
            check_user_path(&user(1), Uuid::from_u128(2), true),
            Err(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            check_user_path(&user(1), Uuid::from_u128(2), false),
            Err(StatusCode::FORBIDDEN)
        );
    }

    #[test]
    fn admin_read_of_other_user_ok() {
        assert_eq!(
            check_user_path(&admin(1), Uuid::from_u128(2), false),
            Ok(())
        );
    }

    #[test]
    fn admin_write_for_other_user_is_403() {
        assert_eq!(
            check_user_path(&admin(1), Uuid::from_u128(2), true),
            Err(StatusCode::FORBIDDEN)
        );
    }

    #[test]
    fn check_owner_other_user_is_404() {
        assert_eq!(
            check_owner(&user(1), Uuid::from_u128(2), false),
            Err(StatusCode::NOT_FOUND)
        );
        assert_eq!(
            check_owner(&admin(1), Uuid::from_u128(2), true),
            Err(StatusCode::NOT_FOUND)
        );
    }

    #[test]
    fn check_owner_admin_read_ok() {
        assert_eq!(check_owner(&admin(1), Uuid::from_u128(2), false), Ok(()));
        assert_eq!(check_owner(&user(1), Uuid::from_u128(1), true), Ok(()));
    }

    #[test]
    fn require_admin_rejects_user() {
        assert_eq!(require_admin(&user(1)), Err(StatusCode::FORBIDDEN));
        assert_eq!(require_admin(&admin(1)), Ok(()));
    }
}
