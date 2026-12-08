#!/usr/bin/env bash
# Spins up throwaway Postgres + Redis + TigerBeetle containers, boots the real backend
# binary against them, runs the integration test suite, then tears everything
# down. This is the single source of truth for the `integration` job in
# .github/workflows/ci.yaml and backend_ci.yaml (they just call this script
# inside `nix develop`).
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

# --- config (all overridable from the environment) ----------------------------
PG_CONTAINER="${PG_CONTAINER:-backend-integration-pg}"
DB_PORT="${DB_PORT:-5433}"
DATABASE_URL="postgres://postgres:postgres@127.0.0.1:${DB_PORT}/backend"

TB_CONTAINER="${TB_CONTAINER:-backend-integration-tb}"
TB_PORT="${TB_PORT:-3000}"
# cn-tigerbeetle 0.1.2 (published 2025-12-12) speaks the protocol of the
# TigerBeetle 0.16.67 release (2025-12-15). If the client is ever bumped and
# the handshake starts failing with "client release too low/high", bump this
# tag to the server release that matches the new client.
TB_IMAGE="${TB_IMAGE:-ghcr.io/tigerbeetle/tigerbeetle:0.16.67}"
TB_CLUSTER_ID="${TB_CLUSTER_ID:-0}"
TB_IP_ADRESSES="${TB_IP_ADRESSES:-127.0.0.1:${TB_PORT}}"
export TB_CLUSTER_ID TB_IP_ADRESSES

REDIS_CONTAINER="${REDIS_CONTAINER:-backend-integration-redis}"
REDIS_PORT="${REDIS_PORT:-6380}"
REDIS_URL="${REDIS_URL:-redis://127.0.0.1:${REDIS_PORT}}"
export REDIS_URL

ENGINE_IMAGE="${ENGINE_IMAGE:-tradingengine-integration}"
ENGINE_CONTAINER="${ENGINE_CONTAINER:-backend-integration-engine}"
ENGINE_PORT="${ENGINE_PORT:-50051}"
ENGINE_URL="${ENGINE_URL:-http://127.0.0.1:${ENGINE_PORT}}"
export ENGINE_URL

# Login settings. No Keycloak runs here: the tests mint their own sessions in Redis, so the OIDC
# values only need to be well-formed. ALLOWED_ORIGIN is also what the tests send as their Origin.
export OIDC_ISSUER_URL="${OIDC_ISSUER_URL:-http://127.0.0.1:9/realms/none}"
export OIDC_CLIENT_ID="${OIDC_CLIENT_ID:-trading-app}"
export OIDC_CLIENT_SECRET="${OIDC_CLIENT_SECRET:-integration-test-secret}"
export OIDC_REDIRECT_URL="${OIDC_REDIRECT_URL:-http://localhost:3000/api/v1/auth/callback}"
export FRONTEND_URL="${FRONTEND_URL:-http://localhost:3000/}"
export ALLOWED_ORIGIN="${ALLOWED_ORIGIN:-http://localhost:3000}"
export COOKIE_SECURE="${COOKIE_SECURE:-false}"

BACKEND_PORT="${BACKEND_PORT:-8000}"
SERVER_LOG="$(mktemp)"
BACKEND_PID=""

cleanup() {
  local code=$?
  if [[ $code -ne 0 ]]; then
    echo "==> FAILED (exit $code); dumping diagnostics" >&2
    echo "----- docker ps -a -----" >&2
    docker ps -a >&2 2>&1 || true
    echo "----- backend log -----" >&2
    cat "$SERVER_LOG" >&2 2>&1 || true
    echo "----- postgres log (tail) -----" >&2
    docker logs --tail 50 "$PG_CONTAINER" >&2 2>&1 || true
    echo "----- redis log (tail) -----" >&2
    docker logs --tail 50 "$REDIS_CONTAINER" >&2 2>&1 || true
    echo "----- tigerbeetle log -----" >&2
    docker logs "$TB_CONTAINER" >&2 2>&1 || true
    echo "----- trading engine health / log -----" >&2
    docker inspect -f '{{json .State.Health}}' "$ENGINE_CONTAINER" >&2 2>&1 || true
    docker logs "$ENGINE_CONTAINER" >&2 2>&1 || true
  fi
  if [[ -n "$BACKEND_PID" ]] && kill -0 "$BACKEND_PID" 2>/dev/null; then
    kill "$BACKEND_PID" 2>/dev/null || true
    wait "$BACKEND_PID" 2>/dev/null || true
  fi
  # `cargo run` spawns the binary as a child, which outlives a kill of cargo
  pkill -f 'target/debug/backend' 2>/dev/null || true
  docker rm -f "$PG_CONTAINER" "$TB_CONTAINER" "$ENGINE_CONTAINER" "$REDIS_CONTAINER" >/dev/null 2>&1 || true
  rm -f "$SERVER_LOG"
}
trap cleanup EXIT

container_running() {
  [[ "$(docker inspect -f '{{.State.Running}}' "$1" 2>/dev/null)" == "true" ]]
}

# Raw HTTP/1.0 GET against the backend via bash's /dev/tcp (curl is not in the
# nix devshell and misbehaves there). Echoes the numeric status, or nothing on a
# refused connection.
http_status() {
  local path=$1 line
  exec 9<>"/dev/tcp/127.0.0.1/${BACKEND_PORT}" 2>/dev/null || return 1
  printf 'GET %s HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n' "$path" >&9 || { exec 9>&- 9<&-; return 1; }
  IFS=' ' read -r _ line _ <&9 || line=""
  exec 9>&- 9<&- 2>/dev/null || true
  printf '%s' "$line"
}

# Full raw response, for diagnostics.
http_dump() {
  local path=$1
  exec 9<>"/dev/tcp/127.0.0.1/${BACKEND_PORT}" 2>/dev/null || { echo "(connection refused)"; return; }
  printf 'GET %s HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n' "$path" >&9
  cat <&9 || true
  exec 9>&- 9<&- 2>/dev/null || true
}

# --- postgres --------------------------------------------------------------
echo "==> starting postgres ($PG_CONTAINER on :$DB_PORT)"
docker rm -f "$PG_CONTAINER" >/dev/null 2>&1 || true
docker run -d --name "$PG_CONTAINER" \
  -e POSTGRES_USER=postgres \
  -e POSTGRES_PASSWORD=postgres \
  -e POSTGRES_DB=backend \
  -p "${DB_PORT}:5432" \
  postgres:16 >/dev/null

echo "==> waiting for postgres"
pg_ready=false
for _ in $(seq 1 60); do
  if ! container_running "$PG_CONTAINER"; then
    echo "postgres container exited" >&2
    exit 1
  fi
  # -d backend so we don't pass while initdb's bootstrap server is up but the
  # real one (with our DB) isn't listening on TCP yet
  if docker exec "$PG_CONTAINER" pg_isready -U postgres -d backend -q >/dev/null 2>&1; then
    pg_ready=true
    break
  fi
  sleep 1
done
[[ "$pg_ready" == true ]] || { echo "postgres never became ready" >&2; exit 1; }

# --- redis -----------------------------------------------------------------
echo "==> starting redis ($REDIS_CONTAINER on :$REDIS_PORT)"
docker rm -f "$REDIS_CONTAINER" >/dev/null 2>&1 || true
docker run -d --name "$REDIS_CONTAINER" \
  -p "${REDIS_PORT}:6379" \
  redis:7-alpine >/dev/null

echo "==> waiting for redis"
redis_ready=false
for _ in $(seq 1 30); do
  if ! container_running "$REDIS_CONTAINER"; then
    echo "redis container exited" >&2
    exit 1
  fi
  if [[ "$(docker exec "$REDIS_CONTAINER" redis-cli ping 2>/dev/null || true)" == "PONG" ]]; then
    redis_ready=true
    break
  fi
  sleep 1
done
[[ "$redis_ready" == true ]] || { echo "redis never answered PING" >&2; exit 1; }

# --- tigerbeetle (single replica, development mode) ------------------------
# --development drops the O_DIRECT / fsync requirements (CI filesystems often
# can't do direct IO) and shrinks the batch size, so one node fits comfortably
# in a CI runner. seccomp=unconfined + IPC_LOCK are required for io_uring and
# mlock, same as the tigerbeetle services in compose.yaml. The binary lives at
# /tigerbeetle in the (alpine) image and is NOT on $PATH.
echo "==> starting tigerbeetle ($TB_CONTAINER on :$TB_PORT, image $TB_IMAGE)"
docker rm -f "$TB_CONTAINER" >/dev/null 2>&1 || true
docker run -d --name "$TB_CONTAINER" \
  --security-opt seccomp=unconfined \
  --cap-add IPC_LOCK \
  -e TB_CLUSTER_ID="$TB_CLUSTER_ID" \
  -p "${TB_PORT}:3000" \
  --entrypoint /bin/sh \
  "$TB_IMAGE" -c '
    set -e
    FILE=/tmp/0.tigerbeetle
    [ -f "$FILE" ] || /tigerbeetle format --cluster="$TB_CLUSTER_ID" --replica=0 --replica-count=1 --development "$FILE"
    exec /tigerbeetle start --addresses=0.0.0.0:3000 --development "$FILE"
  ' >/dev/null

echo "==> waiting for tigerbeetle"
tb_ready=false
for _ in $(seq 1 60); do
  if ! container_running "$TB_CONTAINER"; then
    echo "tigerbeetle container exited" >&2
    exit 1
  fi
  if docker logs "$TB_CONTAINER" 2>&1 | grep -q 'listening on'; then
    tb_ready=true
    break
  fi
  sleep 1
done
[[ "$tb_ready" == true ]] || { echo "tigerbeetle never logged 'listening on'" >&2; exit 1; }

# --- trading engine ---------------------------------------------------------
# Same image and healthcheck as compose.yaml; the backend connects to it at boot.
echo "==> building trading engine image ($ENGINE_IMAGE)"
docker build -q -t "$ENGINE_IMAGE" -f ../tradingengine/Dockerfile .. >/dev/null

echo "==> starting trading engine ($ENGINE_CONTAINER on :$ENGINE_PORT)"
docker rm -f "$ENGINE_CONTAINER" >/dev/null 2>&1 || true
docker run -d --name "$ENGINE_CONTAINER" \
  -p "${ENGINE_PORT}:50051" \
  --health-cmd "grpc_health_probe -addr=localhost:50051 -service=trading.v1.TradingEngine" \
  --health-start-period 30s \
  --health-start-interval 1s \
  --health-interval 10s \
  --health-timeout 3s \
  --health-retries 3 \
  "$ENGINE_IMAGE" >/dev/null

echo "==> waiting for trading engine"
engine_ready=false
for _ in $(seq 1 60); do
  case "$(docker inspect -f '{{.State.Health.Status}}' "$ENGINE_CONTAINER" 2>/dev/null || echo missing)" in
    healthy) engine_ready=true; break ;;
    unhealthy|missing) echo "trading engine container is unhealthy or gone" >&2; exit 1 ;;
  esac
  sleep 1
done
[[ "$engine_ready" == true ]] || { echo "trading engine never became healthy" >&2; exit 1; }

# --- backend --------------------------------------------------------------
echo "==> building backend"
DATABASE_URL="$DATABASE_URL" cargo build --locked

echo "==> starting backend (logs: $SERVER_LOG)"
DATABASE_URL="$DATABASE_URL" nohup cargo run --locked >"$SERVER_LOG" 2>&1 &
BACKEND_PID=$!

echo "==> waiting for backend"
ready=false
for _ in $(seq 1 60); do
  if ! kill -0 "$BACKEND_PID" 2>/dev/null; then
    echo "backend process exited early" >&2
    exit 1
  fi
  if [[ "$(http_status /api/v1/markets || true)" == "200" ]]; then
    ready=true
    break
  fi
  sleep 1
done
if [[ "$ready" != "true" ]]; then
  echo "backend did not become ready in time; last response:" >&2
  http_dump /api/v1/markets >&2
  exit 1
fi

# --- tests ---------------------------------------------------------------
echo "==> running integration tests"
DATABASE_URL="$DATABASE_URL" cargo test --locked --test integration_test --test auth_routes_test --test auth_test --test leaderboard_test

echo "==> running consumer tests"
DATABASE_URL="$DATABASE_URL" cargo test --locked --test consumer_test
