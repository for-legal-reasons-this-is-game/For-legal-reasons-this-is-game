#!/usr/bin/env bash
# =============================================================================
#  Deploys Keycloak behind the ingress controller, with HTTPS.
#
#  - makes a self-signed CA and a certificate for keycloak.localhost and localhost (once),
#    in the Secret keycloak-tls (keycloak namespace). The CA certificate is also put in the
#    ConfigMap local-ca (transcendence namespace) for the backend to trust, and saved to
#    $LOCAL_CA_EXPORT for your browser.
#  - makes the ConfigMap keycloak-realm from keycloak/realm-e2e.json, which Keycloak imports
#  - makes Keycloak's Secrets from .env: its admin and database passwords (only if they are not
#    there yet, because the database keeps the one it was made with) and the realm's passwords
#  - makes the ConfigMap keycloak-theme from keycloak/theme, the login pages, and selects it
#  - sends keycloak.localhost to the ingress controller inside the cluster (CoreDNS rewrite)
#  - applies keycloak/minikube and waits for Keycloak
#
#  Needs: kubectl, openssl, jq, and the ingress controller (minikube addons enable ingress).
#  Safe to run again.
# =============================================================================
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$PWD"
LOCAL_CA_EXPORT="${LOCAL_CA_EXPORT:-$HOME/transcendence-notes/local-ca.crt}"

log() { echo "[keycloak] $*"; }
die() { echo "[keycloak] ERROR: $*" >&2; exit 1; }

for tool in kubectl openssl jq; do
  command -v "$tool" >/dev/null || die "$tool is not installed"
done
kubectl -n ingress-nginx get deploy ingress-nginx-controller >/dev/null 2>&1 \
  || die "the ingress controller is not installed (minikube addons enable ingress)"

kubectl apply -f "$ROOT/k8s/namespace.yaml" -f "$ROOT/keycloak/k8s/namespace.yaml" >/dev/null

# --- certificate -----------------------------------------------------------------------
if ! kubectl -n keycloak get secret keycloak-tls >/dev/null 2>&1; then
  log "making a self-signed CA and a certificate for keycloak.localhost"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=transcendence local CA" \
    -keyout "$tmp/ca.key" -out "$tmp/ca.crt" 2>/dev/null
  openssl req -newkey rsa:2048 -nodes -subj "/CN=keycloak.localhost" \
    -keyout "$tmp/tls.key" -out "$tmp/tls.csr" 2>/dev/null
  printf 'subjectAltName=DNS:keycloak.localhost,DNS:localhost\nextendedKeyUsage=serverAuth\n' >"$tmp/san.cnf"
  openssl x509 -req -in "$tmp/tls.csr" -CA "$tmp/ca.crt" -CAkey "$tmp/ca.key" -CAcreateserial \
    -days 825 -extfile "$tmp/san.cnf" -out "$tmp/tls.crt" 2>/dev/null
  kubectl -n keycloak create secret generic keycloak-tls --type=kubernetes.io/tls \
    --from-file=tls.crt="$tmp/tls.crt" --from-file=tls.key="$tmp/tls.key" \
    --from-file=ca.crt="$tmp/ca.crt" >/dev/null
fi
# the same certificate (it covers localhost too) for the site's Ingress, which needs it in its namespace
kubectl -n keycloak get secret keycloak-tls -o json \
  | jq '{apiVersion:"v1",kind:"Secret",type:"kubernetes.io/tls",metadata:{name:"site-tls",namespace:"transcendence"},data:{"tls.crt":.data["tls.crt"],"tls.key":.data["tls.key"]}}' \
  | kubectl apply -f - >/dev/null
CA="$(kubectl -n keycloak get secret keycloak-tls -o jsonpath='{.data.ca\.crt}' | base64 -d)"
kubectl -n transcendence create configmap local-ca --from-literal=ca.crt="$CA" \
  --dry-run=client -o yaml | kubectl apply -f - >/dev/null
mkdir -p "$(dirname "$LOCAL_CA_EXPORT")"
printf '%s\n' "$CA" >"$LOCAL_CA_EXPORT"
log "CA certificate for your browser: $LOCAL_CA_EXPORT"

# --- realm -----------------------------------------------------------------------------
[ -f "$ROOT/.env" ] || die "no .env: copy .env.example"
(
  set -a && . "$ROOT/.env" && set +a
  for v in KEYCLOAK_ADMIN_PASSWORD KEYCLOAK_DB_PASSWORD OIDC_CLIENT_SECRET KEYCLOAK_BACKEND_SECRET \
    E2E_USER_PASSWORD E2E_ADMIN_PASSWORD; do
    [ -n "${!v:-}" ] || die "$v is not set in .env: add it from .env.example"
  done
  # never overwritten: Postgres and Keycloak take these on their first start and keep them
  kubectl -n keycloak get secret keycloak-db-credentials >/dev/null 2>&1 ||
    kubectl -n keycloak create secret generic keycloak-db-credentials \
      --from-literal=POSTGRES_USER=keycloak --from-literal=POSTGRES_DB=keycloak \
      --from-literal=POSTGRES_PASSWORD="$KEYCLOAK_DB_PASSWORD" >/dev/null
  kubectl -n keycloak get secret keycloak-admin-credentials >/dev/null 2>&1 ||
    kubectl -n keycloak create secret generic keycloak-admin-credentials \
      --from-literal=KC_BOOTSTRAP_ADMIN_USERNAME=admin \
      --from-literal=KC_BOOTSTRAP_ADMIN_PASSWORD="$KEYCLOAK_ADMIN_PASSWORD" >/dev/null
  kubectl -n keycloak create secret generic keycloak-realm-secrets \
    --from-literal=OIDC_CLIENT_SECRET="$OIDC_CLIENT_SECRET" \
    --from-literal=KEYCLOAK_BACKEND_SECRET="$KEYCLOAK_BACKEND_SECRET" \
    --from-literal=E2E_USER_PASSWORD="$E2E_USER_PASSWORD" \
    --from-literal=E2E_ADMIN_PASSWORD="$E2E_ADMIN_PASSWORD" \
    --dry-run=client -o yaml | kubectl apply -f - >/dev/null
)
kubectl -n keycloak create configmap keycloak-realm \
  --from-file=realm-e2e.json="$ROOT/keycloak/realm-e2e.json" \
  --dry-run=client -o yaml | kubectl apply -f - >/dev/null

# --- login theme -----------------------------------------------------------------------
THEME="$ROOT/keycloak/theme/flr/login"
theme_result="$(kubectl -n keycloak create configmap keycloak-theme \
  --from-file="$THEME/theme.properties" --from-file="$THEME/messages" \
  --from-file="$THEME/resources/css" --from-file="$THEME/resources/img" \
  --from-file="$THEME/resources/fonts" \
  --dry-run=client -o yaml | kubectl apply -f -)"

# --- keycloak.localhost inside the cluster ---------------------------------------------
kubectl apply -f "$ROOT/keycloak/minikube/edge.yaml" >/dev/null
if ! kubectl -n kube-system get cm coredns -o jsonpath='{.data.Corefile}' | grep -q keycloak.localhost; then
  log "adding the keycloak.localhost rewrite to CoreDNS"
  kubectl -n kube-system get cm coredns -o json \
    | jq '.data.Corefile |= sub("\\.:53 \\{\n"; ".:53 {\n    rewrite name keycloak.localhost edge.ingress-nginx.svc.cluster.local\n")' \
    | kubectl replace -f - >/dev/null
  kubectl -n kube-system rollout restart deploy/coredns >/dev/null
  kubectl -n kube-system rollout status deploy/coredns --timeout=120s
fi

# --- keycloak --------------------------------------------------------------------------
log "deploying Keycloak"
kubectl apply -k "$ROOT/keycloak/minikube" >/dev/null
kubectl -n keycloak rollout status statefulset/keycloak-db --timeout=300s
# the first start builds the optimized server and imports the realm, which takes a few minutes
kubectl -n keycloak rollout status deploy/keycloak --timeout=600s
# Keycloak caches themes, so a changed one needs a restart
if [[ "$theme_result" == *configured ]]; then
  kubectl -n keycloak rollout restart deploy/keycloak >/dev/null
  kubectl -n keycloak rollout status deploy/keycloak --timeout=600s
fi
# the realm file is only imported once, so realms made earlier are told about the theme here
kubectl -n keycloak exec deploy/keycloak -- sh -c '
  kc=/opt/keycloak/bin/kcadm.sh
  $kc config credentials --config /tmp/kcadm --server http://localhost:8080 --realm master \
    --user "$KC_BOOTSTRAP_ADMIN_USERNAME" --password "$KC_BOOTSTRAP_ADMIN_PASSWORD" >/dev/null &&
  $kc update realms/e2e --config /tmp/kcadm -s loginTheme=flr
  rm -f /tmp/kcadm' || log "could not select the login theme; set it in the admin console (realm e2e, Themes)"
log "Keycloak is up: https://keycloak.localhost:8443 (once start.sh has opened the port)"
