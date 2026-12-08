#!/usr/bin/env bash
# Logs in through the backend the way a browser does, with curl: the backend's /auth/login,
# Keycloak's login form, the backend's /auth/callback. Then checks /auth/me and logs out.
#
# Needs Keycloak (`docker compose up -d` in this folder, realm `e2e`) and a backend started with
# the matching OIDC_* settings (OIDC_ISSUER_URL=http://localhost:8081/realms/e2e,
# OIDC_CLIENT_ID=trading-app, OIDC_CLIENT_SECRET as in the root .env,
# OIDC_REDIRECT_URL=http://localhost:8000/api/v1/auth/callback).
#
# Usage: e2e-login-test.sh [username] [password]
#   e2e-login-test.sh              # a regular user
#   e2e-login-test.sh e2e-admin    # an admin
# Without a password, the user's one is read from the root .env.
set -euo pipefail

BACKEND_URL="${BACKEND_URL:-http://localhost:8000}"
# Must equal the backend's ALLOWED_ORIGIN: logout is a POST, so it needs an Origin header.
ALLOWED_ORIGIN="${ALLOWED_ORIGIN:-http://localhost:5173}"
USERNAME="${1:-e2e-user}"
ENV_FILE="$(dirname "$0")/../../.env"
PASSWORD_KEY=E2E_USER_PASSWORD
[[ "$USERNAME" == e2e-admin ]] && PASSWORD_KEY=E2E_ADMIN_PASSWORD
PASSWORD="${2:-$(sed -n "s/^$PASSWORD_KEY=//p" "$ENV_FILE")}"

backend_jar=$(mktemp)
keycloak_jar=$(mktemp)
trap 'rm -f "$backend_jar" "$keycloak_jar"' EXIT

# Prints the Location header of a request without following it.
redirect_of() { curl -s -o /dev/null -w '%{redirect_url}' "$@"; }

echo "==> starting the login at ${BACKEND_URL}/api/v1/auth/login"
auth_url=$(redirect_of -c "$backend_jar" "${BACKEND_URL}/api/v1/auth/login")
[[ -n "$auth_url" ]] || { echo "no redirect to Keycloak: is it running, and is the backend configured for it?" >&2; exit 1; }

echo "==> opening Keycloak's login page"
page=$(curl -s -c "$keycloak_jar" -b "$keycloak_jar" "$auth_url")
form_action=$(printf '%s' "$page" | grep -o 'action="[^"]*"' | head -1 | sed 's/^action="//; s/"$//; s/&amp;/\&/g')
[[ -n "$form_action" ]] || { echo "login form not found on Keycloak's page" >&2; exit 1; }

echo "==> sending the credentials of ${USERNAME}"
callback_url=$(redirect_of -c "$keycloak_jar" -b "$keycloak_jar" \
  --data-urlencode "username=${USERNAME}" --data-urlencode "password=${PASSWORD}" \
  --data-urlencode "credentialId=" "$form_action")
[[ "$callback_url" == *"/auth/callback"* ]] || { echo "login refused; Keycloak redirected to: ${callback_url:-nowhere}" >&2; exit 1; }

echo "==> following the callback into the backend"
headers=$(curl -s -o /dev/null -D - -c "$backend_jar" -b "$backend_jar" "$callback_url")
status=$(printf '%s' "$headers" | head -1 | tr -d '\r')
echo "    ${status}"
grep -qi '^set-cookie: session=' <<<"$headers" || { echo "the backend did not set a session cookie:" >&2; echo "$headers" >&2; exit 1; }

echo "==> GET /auth/me"
me=$(curl -s -b "$backend_jar" "${BACKEND_URL}/api/v1/auth/me")
echo "    ${me}"

echo "==> POST /auth/logout"
code=$(curl -s -o /dev/null -w '%{http_code}' -b "$backend_jar" -c "$backend_jar" -X POST -H "Origin: ${ALLOWED_ORIGIN}" "${BACKEND_URL}/api/v1/auth/logout")
echo "    ${code} (expected 204)"
[[ "$code" == "204" ]]

code=$(curl -s -o /dev/null -w '%{http_code}' -b "$backend_jar" "${BACKEND_URL}/api/v1/auth/me")
echo "==> GET /auth/me after logout: ${code} (expected 401)"
[[ "$code" == "401" ]]
