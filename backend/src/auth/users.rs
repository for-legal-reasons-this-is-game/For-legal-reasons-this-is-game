//! Links Keycloak accounts to rows in the `users` table.

use sqlx::PgPool;
use uuid::Uuid;

/// Finds the user for a Keycloak account, creating the row on the first login.
///
/// Takes the Keycloak `sub`, the current username and whether the user is part of the house. The
/// last two are written on every login. Returns the user's `user_id`. A single statement does the work, so two simultaneous
/// first logins for the same `sub` end up with one row. Fails only on a database error.
pub async fn upsert_user(
    pool: &PgPool,
    sub: &str,
    username: &str,
    is_house: bool,
) -> sqlx::Result<Uuid> {
    sqlx::query_scalar(
        "INSERT INTO users (user_name, keycloak_sub, is_house) VALUES ($2, $1, $3) \
         ON CONFLICT (keycloak_sub) WHERE keycloak_sub IS NOT NULL \
         DO UPDATE SET user_name = EXCLUDED.user_name, is_house = EXCLUDED.is_house \
         RETURNING user_id",
    )
    .bind(sub)
    .bind(username)
    .bind(is_house)
    .fetch_one(pool)
    .await
}
