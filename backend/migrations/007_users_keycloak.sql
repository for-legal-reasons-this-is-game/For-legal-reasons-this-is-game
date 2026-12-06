-- Links a user to their Keycloak account (the `sub` claim). Users created before
-- the Keycloak login, and the system user, have no value.
ALTER TABLE users ADD COLUMN IF NOT EXISTS keycloak_sub TEXT;

CREATE UNIQUE INDEX IF NOT EXISTS users_keycloak_sub ON users(keycloak_sub) WHERE keycloak_sub IS NOT NULL;
