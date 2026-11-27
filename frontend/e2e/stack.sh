#!/usr/bin/env bash
# A throwaway backend for the end-to-end tests (see "End-to-end tests" in README.md).
#
# Postgres, TigerBeetle and Redis run in containers; the trading engine and the backend are
# built from this checkout and run natively; then e2e/seed.ts adds the test data. It prints
# "e2e stack: ready" and runs until it's stopped (Ctrl+C, or Playwright after the tests),
# then removes the containers and stops both processes, so every run starts from an empty
# database. Logs, and seed.json with the IDs of the test data, are in e2e/.stack/.
#
# The backend's port 8000 and the engine's 50051 are fixed in their code, so the dev stack
# (compose.yaml) has to be stopped first. Written for macOS's bash 3.2.
set -euo pipefail

FRONTEND="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ROOT="$(dirname "$FRONTEND")"
STATE="$FRONTEND/e2e/.stack"

# The images compose.yaml uses, and Redis as in backend/scripts/integration-test.sh.
# The containers get their own names and ports, so they don't touch the dev stack.
PG_IMAGE=postgres:16-alpine
TB_IMAGE=ghcr.io/tigerbeetle/tigerbeetle
REDIS_IMAGE=redis:7-alpine
PG=frontend-e2e-postgres
TB=frontend-e2e-tigerbeetle
REDIS=frontend-e2e-redis
PG_PORT=55433
TB_PORT=3401
REDIS_PORT=56380

log() { echo "e2e stack: $*"; }
fail() {
    echo "e2e stack: $*" >&2
    exit 1
}

# Whether something accepts connections on this local port (bash's /dev/tcp, no tools needed)
port_open() { (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }

# wait_until <what> <seconds> <command...>: runs the command every second until it succeeds
wait_until() {
    local what=$1 seconds=$2 i
    shift 2
    for i in $(seq "$seconds"); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 1
    done
    echo "e2e stack: $what didn't start within $seconds seconds" >&2
    return 1
}

docker info >/dev/null 2>&1 || fail "Docker isn't running. Start it and try again."
for port in 8000 50051; do
    if port_open "$port"; then
        fail "port $port is in use. Stop what uses it (the dev stack: docker compose down) and try again."
    fi
done

mkdir -p "$STATE"
rm -f "$STATE/seed.json"

log "building the trading engine and the backend (the first build takes a few minutes)"
for crate in tradingengine backend; do
    if ! (cd "$ROOT/$crate" && cargo build --locked) >"$STATE/build-$crate.log" 2>&1; then
        tail -n 30 "$STATE/build-$crate.log" >&2
        fail "building $crate failed (the whole output is in e2e/.stack/build-$crate.log)"
    fi
done

ENGINE_PID=""
BACKEND_PID=""
stop() {
    trap - EXIT
    if [ -n "$BACKEND_PID" ]; then kill "$BACKEND_PID" 2>/dev/null || true; fi
    if [ -n "$ENGINE_PID" ]; then kill "$ENGINE_PID" 2>/dev/null || true; fi
    docker rm -f "$PG" "$TB" "$REDIS" >/dev/null 2>&1 || true
    log "stopped"
}
# Set only now, so a failed check above can't remove the containers of a stack that's
# already running
trap stop EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# left over from a run that was killed before it could clean up
docker rm -f "$PG" "$TB" "$REDIS" >/dev/null 2>&1 || true

log "starting Postgres, TigerBeetle and Redis"
docker run -d --name "$PG" -e POSTGRES_PASSWORD=e2e -p "127.0.0.1:$PG_PORT:5432" \
    "$PG_IMAGE" >/dev/null
# One replica in development mode (no direct IO), with a small cache. The binary isn't on
# the image's PATH.
docker run -d --name "$TB" --cap-add IPC_LOCK --security-opt seccomp=unconfined \
    -p "127.0.0.1:$TB_PORT:3000" --entrypoint /bin/sh "$TB_IMAGE" -c '
        /tigerbeetle format --cluster=0 --replica=0 --replica-count=1 --development /tmp/0.tigerbeetle &&
        exec /tigerbeetle start --addresses=0.0.0.0:3000 --development --cache-grid=256MiB /tmp/0.tigerbeetle' \
    >/dev/null
docker run -d --name "$REDIS" -p "127.0.0.1:$REDIS_PORT:6379" "$REDIS_IMAGE" >/dev/null

# over TCP: while Postgres sets itself up, a temporary server answers on the socket only
wait_until Postgres 60 docker exec "$PG" pg_isready -h 127.0.0.1 -U postgres
wait_until Redis 30 docker exec "$REDIS" redis-cli ping
tigerbeetle_listening() { docker logs "$TB" 2>&1 | grep -q "listening on"; }
wait_until TigerBeetle 60 tigerbeetle_listening

export DATABASE_URL="postgres://postgres:e2e@127.0.0.1:$PG_PORT/postgres"
export TB_CLUSTER_ID=0
export TB_IP_ADRESSES="127.0.0.1:$TB_PORT"
export ENGINE_URL=http://127.0.0.1:50051
export REDIS_URL="redis://127.0.0.1:$REDIS_PORT"
# for engine versions that keep their state in Redis and read commands from a Redis router
export ROUTER_REDIS_URL="$REDIS_URL"
export ENGINE_INSTANCE=e2e

log "starting the trading engine and the backend"
(cd "$ROOT/tradingengine" && exec "${CARGO_TARGET_DIR:-target}/debug/tradingengine") \
    >"$STATE/engine.log" 2>&1 &
ENGINE_PID=$!
if ! wait_until "The trading engine" 30 port_open 50051; then
    tail -n 20 "$STATE/engine.log" >&2
    exit 1
fi
(cd "$ROOT/backend" && exec "${CARGO_TARGET_DIR:-target}/debug/backend") \
    >"$STATE/backend.log" 2>&1 &
BACKEND_PID=$!
if ! wait_until "The backend" 60 curl -fsS http://127.0.0.1:8000/api/v1/users; then
    tail -n 30 "$STATE/backend.log" >&2
    exit 1
fi

log "adding the test data"
node "$FRONTEND/e2e/seed.ts"
log "ready: the backend is on http://127.0.0.1:8000 (stop with Ctrl+C)"

# Stay up until stopped, or until the engine or the backend stops by itself. `wait` returns
# as soon as a signal comes (a plain `sleep` would finish first, and bash would print
# "Terminated" when the signal ends it).
while kill -0 "$ENGINE_PID" 2>/dev/null && kill -0 "$BACKEND_PID" 2>/dev/null; do
    sleep 1 &
    wait $! || true
done
fail "the trading engine or the backend stopped (logs in e2e/.stack/)"
