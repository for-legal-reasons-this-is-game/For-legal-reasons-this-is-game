#!/usr/bin/env bash
# =============================================================================
#  Sets up Infisical in the cluster and fills it from the repository's root .env.
#
#  1. makes the `infisical` namespace and the Secret `infisical-server` (from .env)
#  2. deploys Infisical, its Postgres and its Redis (infisical/k8s/)
#  3. installs the Infisical Kubernetes operator (infisical/operator/), which turns the
#     InfisicalSecret resources (backend/k8s/infisical-secret.yaml) into Kubernetes Secrets
#  4. bootstraps Infisical: admin, organization, project, the secrets named in
#     INFISICAL_APP_SECRETS, and a machine identity. The identity's credentials go into the
#     Secret `infisical-universal-auth` in the `transcendence` namespace, where the operator
#     reads them.
#
#  Safe to run again: once `infisical-universal-auth` exists, step 4 is skipped.
#  `infisical/seed.sh --reset` deletes Infisical (and so everything in it) and starts over.
#
#  Needs: kubectl (pointing at the cluster), curl, jq.
# =============================================================================
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$PWD"
ENV_FILE="${ENV_FILE:-$ROOT/.env}"
LOCAL_PORT="${INFISICAL_LOCAL_PORT:-18080}"
APP_NAMESPACE=transcendence
CREDENTIALS_SECRET=infisical-universal-auth

log() { echo "[infisical] $*"; }
die() { echo "[infisical] ERROR: $*" >&2; exit 1; }

for tool in kubectl curl jq; do
  command -v "$tool" >/dev/null || die "$tool is not installed"
done
[ -f "$ENV_FILE" ] || die "$ENV_FILE not found (copy .env.example to .env)"

# the same .env docker compose reads
set -a
# shellcheck disable=SC1090
. "$ENV_FILE"
set +a
for v in INFISICAL_ENCRYPTION_KEY INFISICAL_AUTH_SECRET INFISICAL_DB_PASSWORD INFISICAL_SITE_URL \
  INFISICAL_ADMIN_EMAIL INFISICAL_ADMIN_PASSWORD INFISICAL_ORG_NAME INFISICAL_PROJECT_NAME \
  INFISICAL_PROJECT_SLUG INFISICAL_APP_SECRETS; do
  [ -n "${!v:-}" ] || die "$v is not set in $ENV_FILE"
done
ENV_SLUG="${INFISICAL_ENV:-prod}"

# backend/k8s/infisical-secret.yaml names the project and the environment the operator reads
SECRET_CR="$ROOT/backend/k8s/infisical-secret.yaml"
grep -q "projectSlug: $INFISICAL_PROJECT_SLUG\$" "$SECRET_CR" \
  || die "INFISICAL_PROJECT_SLUG=$INFISICAL_PROJECT_SLUG, but $SECRET_CR has another projectSlug"
grep -q "envSlug: $ENV_SLUG\$" "$SECRET_CR" \
  || die "INFISICAL_ENV=$ENV_SLUG, but $SECRET_CR has another envSlug"

# --- --reset --------------------------------------------------------------------------
if [ "${1:-}" = "--reset" ]; then
  log "resetting: deleting the infisical namespace and the machine identity's credentials"
  kubectl delete namespace infisical --ignore-not-found --wait=true
  kubectl -n "$APP_NAMESPACE" delete secret "$CREDENTIALS_SECRET" --ignore-not-found
fi

# --- 1. namespaces and the server's own secrets ----------------------------------------
kubectl apply -f "$ROOT/k8s/namespace.yaml" -f "$ROOT/infisical/k8s/namespace.yaml" >/dev/null
# ENCRYPTION_KEY and AUTH_SECRET must never change once Infisical has been bootstrapped
kubectl -n infisical create secret generic infisical-server \
  --from-literal=ENCRYPTION_KEY="$INFISICAL_ENCRYPTION_KEY" \
  --from-literal=AUTH_SECRET="$INFISICAL_AUTH_SECRET" \
  --from-literal=SITE_URL="$INFISICAL_SITE_URL" \
  --from-literal=INFISICAL_DB_PASSWORD="$INFISICAL_DB_PASSWORD" \
  --from-literal=DB_CONNECTION_URI="postgres://infisical:${INFISICAL_DB_PASSWORD}@infisical-db:5432/infisical" \
  --dry-run=client -o yaml | kubectl apply -f - >/dev/null

# --- 2. Infisical ----------------------------------------------------------------------
log "deploying Infisical"
kubectl apply -f "$ROOT/infisical/k8s/postgres.yaml" -f "$ROOT/infisical/k8s/redis.yaml" \
  -f "$ROOT/infisical/k8s/infisical.yaml" >/dev/null
kubectl -n infisical rollout status deploy/infisical-db --timeout=300s
kubectl -n infisical rollout status deploy/infisical-redis --timeout=300s
# the first start runs all the migrations on an empty database, which can take minutes
kubectl -n infisical rollout status deploy/infisical --timeout=900s

# --- 3. the operator -------------------------------------------------------------------
log "installing the Infisical operator"
kubectl apply --server-side --force-conflicts -n infisical-operator-system \
  -f "$ROOT/infisical/operator/install-secrets-operator.yaml" >/dev/null
kubectl -n infisical-operator-system rollout status \
  deploy/infisical-opera-controller-manager --timeout=300s

# --- 4. bootstrap and seed -------------------------------------------------------------
if kubectl -n "$APP_NAMESPACE" get secret "$CREDENTIALS_SECRET" >/dev/null 2>&1; then
  log "already provisioned ($CREDENTIALS_SECRET exists) - nothing to seed. Use --reset to start over."
  exit 0
fi

kubectl -n infisical port-forward svc/infisical "$LOCAL_PORT:8080" >/dev/null 2>&1 &
PORT_FORWARD_PID=$!
trap 'kill "$PORT_FORWARD_PID" 2>/dev/null || true' EXIT
DOMAIN="http://127.0.0.1:$LOCAL_PORT"
for _ in $(seq 1 30); do
  curl -sf "$DOMAIN/api/status" >/dev/null 2>&1 && break
  sleep 1
done
curl -sf "$DOMAIN/api/status" >/dev/null 2>&1 || die "Infisical does not answer on $DOMAIN"

log "bootstrapping the instance (admin: $INFISICAL_ADMIN_EMAIL)"
BOOT="$(curl -sS -X POST "$DOMAIN/api/v1/admin/bootstrap" \
  -H "Content-Type: application/json" \
  -d "$(jq -n --arg e "$INFISICAL_ADMIN_EMAIL" --arg p "$INFISICAL_ADMIN_PASSWORD" \
        --arg o "$INFISICAL_ORG_NAME" '{email:$e,password:$p,organization:$o}')")"
TOKEN="$(echo "$BOOT" | jq -r '.identity.credentials.token // empty')"
ORG_ID="$(echo "$BOOT" | jq -r '.organization.id // empty')"
[ -n "$TOKEN" ] && [ -n "$ORG_ID" ] || die "bootstrap failed: $BOOT

If Infisical already has an admin, but $CREDENTIALS_SECRET is gone, run: infisical/seed.sh --reset"

api() { # api METHOD PATH [JSON_BODY]
  local method="$1" path="$2" body="${3:-}" out
  out="$(curl -sS -X "$method" "$DOMAIN$path" \
    -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
    ${body:+-d "$body"} -w '\n%{http_code}')"
  local code="${out##*$'\n'}"
  [ "$code" -lt 300 ] || { echo "$method $path -> $code: ${out%$'\n'*}" >&2; return 1; }
  echo "${out%$'\n'*}"
}

log "creating project '$INFISICAL_PROJECT_NAME'"
PROJECT="$(api POST /api/v1/projects "$(jq -n --arg n "$INFISICAL_PROJECT_NAME" \
  --arg s "$INFISICAL_PROJECT_SLUG" '{projectName:$n,slug:$s,type:"secret-manager"}')")" \
  || die "project creation failed"
PROJECT_ID="$(echo "$PROJECT" | jq -r '.project.id // empty')"
[ -n "$PROJECT_ID" ] || die "no project id in: $PROJECT"

# --- the secrets from .env ---------------------------------------------------------------
# Compose and Kubernetes name their services differently, so three values are not taken from
# .env as they are:
#   TB_CLUSTER_ID, TB_IP_ADRESSES  compose's TigerBeetle cluster and addresses. The cluster's own
#                                  values are in backend-config (TB_CLUSTER_ID, TB_HOSTS).
#   DATABASE_URL                   points at compose's host `db`; here it is built from
#                                  POSTGRES_USER, POSTGRES_PASSWORD and POSTGRES_DB, with
#                                  Postgres at `backend-postgress`.
SKIP_KEYS=" TB_CLUSTER_ID TB_IP_ADRESSES "
raw_list="${INFISICAL_APP_SECRETS%\"}"
raw_list="${raw_list#\"}"
read -ra APP_KEYS <<<"$raw_list"
secrets_json='[]'
for key in "${APP_KEYS[@]}"; do
  if [[ "$SKIP_KEYS" == *" $key "* ]]; then
    log "  skipping $key (compose only)"
    continue
  fi
  value="${!key:-}"
  if [ "$key" = "DATABASE_URL" ]; then
    : "${POSTGRES_USER:?POSTGRES_USER is not set}" "${POSTGRES_PASSWORD:?POSTGRES_PASSWORD is not set}" \
      "${POSTGRES_DB:?POSTGRES_DB is not set}"
    value="postgres://$(jq -rn --arg v "$POSTGRES_USER" '$v|@uri'):$(jq -rn --arg v "$POSTGRES_PASSWORD" '$v|@uri')@backend-postgress:5432/$POSTGRES_DB"
  fi
  [ -n "$value" ] || { log "  WARN: $key is empty in $ENV_FILE - skipping"; continue; }
  secrets_json="$(jq -c --arg k "$key" --arg v "$value" '. + [{secretKey:$k,secretValue:$v}]' <<<"$secrets_json")"
done
[ "$(jq length <<<"$secrets_json")" -gt 0 ] || die "none of the keys in INFISICAL_APP_SECRETS had a value"
log "pushing $(jq length <<<"$secrets_json") secrets into '$ENV_SLUG': $(jq -r 'map(.secretKey)|join(" ")' <<<"$secrets_json")"
api POST /api/v3/secrets/batch/raw "$(jq -n --arg p "$PROJECT_ID" --arg e "$ENV_SLUG" \
  --argjson s "$secrets_json" '{workspaceId:$p,environment:$e,secretPath:"/",secrets:$s}')" >/dev/null \
  || die "pushing the secrets failed"

# --- the machine identity the operator logs in with ---------------------------------------
log "creating machine identity 'microservices'"
IDENTITY="$(api POST /api/v1/identities "$(jq -n --arg o "$ORG_ID" \
  '{name:"microservices",organizationId:$o,role:"no-access"}')")" || die "identity creation failed"
IDENTITY_ID="$(echo "$IDENTITY" | jq -r '.identity.id // empty')"
[ -n "$IDENTITY_ID" ] || die "no identity id in: $IDENTITY"

AUTH="$(api POST "/api/v1/auth/universal-auth/identities/$IDENTITY_ID" \
  '{"clientSecretTrustedIps":[{"ipAddress":"0.0.0.0/0"}],"accessTokenTrustedIps":[{"ipAddress":"0.0.0.0/0"}],"accessTokenTTL":7200,"accessTokenMaxTTL":7200,"accessTokenNumUsesLimit":0}')" \
  || die "attaching universal auth failed"
CLIENT_ID="$(echo "$AUTH" | jq -r '.identityUniversalAuth.clientId // empty')"
CLIENT_SECRET="$(api POST "/api/v1/auth/universal-auth/identities/$IDENTITY_ID/client-secrets" \
  '{"description":"kubernetes operator","numUsesLimit":0,"ttl":0}' | jq -r '.clientSecret // empty')" \
  || die "creating the client secret failed"
[ -n "$CLIENT_ID" ] && [ -n "$CLIENT_SECRET" ] || die "no client id or secret"

log "giving the identity read access to the project"
api POST "/api/v2/workspace/$PROJECT_ID/identity-memberships/$IDENTITY_ID" '{"role":"member"}' >/dev/null 2>&1 \
  || api POST "/api/v1/projects/$PROJECT_ID/identities/$IDENTITY_ID" '{"role":"member"}' >/dev/null \
  || die "could not add the identity to the project"

# --- hand the credentials to the operator --------------------------------------------------
kubectl -n "$APP_NAMESPACE" create secret generic "$CREDENTIALS_SECRET" \
  --from-literal=clientId="$CLIENT_ID" \
  --from-literal=clientSecret="$CLIENT_SECRET" >/dev/null
log "provisioned. The operator now writes backend-secrets in $APP_NAMESPACE from Infisical."
