//! Links Keycloak accounts to rows in the `users` table.

use sqlx::PgPool;
use uuid::Uuid;

/// Finds the user for a Keycloak account, creating the row on the first login.
///
/// Takes the Keycloak `sub` and the current username, which is copied into `user_name` on every
/// login. Returns the user's `user_id`. A single statement does the work, so two simultaneous
/// first logins for the same `sub` end up with one row. Fails only on a database error.
pub async fn upsert_user(pool: &PgPool, sub: &str, username: &str) -> sqlx::Result<Uuid> {
    sqlx::query_scalar(
        "INSERT INTO users (user_name, keycloak_sub) VALUES ($2, $1) \
         ON CONFLICT (keycloak_sub) WHERE keycloak_sub IS NOT NULL \
         DO UPDATE SET user_name = EXCLUDED.user_name \
         RETURNING user_id",
    )
    .bind(sub)
    .bind(username)
    .fetch_one(pool)
    .await
}
