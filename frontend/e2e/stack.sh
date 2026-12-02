#!/usr/bin/env bash
# A throwaway backend for the end-to-end tests (see "End-to-end tests" in README.md).
#
# Postgres, TigerBeetle and Redis run in containers. Built from this checkout and run
# natively: the router (it takes the backend's commands for the trading engine and queues
# them in Redis, by market), one trading engine per market (each takes its market's commands
# from Redis and streams what happens to the consumer), the event consumer (it records trades
# and order states) and the backend. Then e2e/seed.ts adds the test data. It prints
# "e2e stack: ready" and runs until it's stopped (Ctrl+C, or Playwright after the tests),
# then stops every process and removes the containers, so every run starts from an empty
# database. Logs, and seed.json with the IDs of the test data, are in e2e/.stack/.
#
# The backend's port 8000 is fixed in its code, so the dev stack (compose.yaml) has to be
# stopped first. Written for macOS's bash 3.2; CI runs it on Linux
# (.github/workflows/frontend.yaml).
set -euo pipefail

FRONTEND="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ROOT="$(dirname "$FRONTEND")"
STATE="$FRONTEND/e2e/.stack"

# The images compose.yaml uses, and Redis as in backend/scripts/integration-test.sh.
# TigerBeetle's release is pinned as in that script (TB_IMAGE overrides it, as there): a
# server only accepts clients from a range of releases, and the untagged image is whichever
# release is newest, so one day it would refuse the backend's client (made for 0.16.67).
# The containers get their own names and ports, so they don't touch the dev stack.
PG_IMAGE=postgres:16-alpine
TB_IMAGE="${TB_IMAGE:-ghcr.io/tigerbeetle/tigerbeetle:0.16.67}"
REDIS_IMAGE=redis:7-alpine
PG=frontend-e2e-postgres
TB=frontend-e2e-tigerbeetle
REDIS=frontend-e2e-redis
PG_PORT=55433
TB_PORT=3401
REDIS_PORT=56380
# The router's and the consumer's own ports (the engines' health port, 50051, isn't used)
ROUTER_PORT=50053
CONSUMER_PORT=50052
# One engine per market e2e/seed.ts creates. The router queues a market's commands under
# its symbol, and an engine takes those of its ENGINE_INSTANCE, so each is named after its
# market. A market created by a test has no engine: its orders wait in Redis.
MARKETS="BTC-USD ETH-USD"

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
for port in 8000 $ROUTER_PORT $CONSUMER_PORT; do
    if port_open "$port"; then
        fail "port $port is in use. Stop what uses it (the dev stack: docker compose down) and try again."
    fi
done

mkdir -p "$STATE"
rm -f "$STATE/seed.json" "$STATE"/*.log

log "building the router, the trading engine and the backend (the first build takes a few minutes)"
for crate in trading_engine_router tradingengine backend; do
    if ! (cd "$ROOT/$crate" && cargo build --locked) >"$STATE/build-$crate.log" 2>&1; then
        tail -n 30 "$STATE/build-$crate.log" >&2
        fail "building $crate failed (the whole output is in e2e/.stack/build-$crate.log)"
    fi
done
# where cargo put a crate's binaries
bin() { echo "${CARGO_TARGET_DIR:-$ROOT/$1/target}/debug/$2"; }

# the processes started below, as "pid pid ..."
PIDS=""
stop() {
    trap - EXIT
    local pid
    for pid in $PIDS; do kill "$pid" 2>/dev/null || true; done
    docker rm -f "$PG" "$TB" "$REDIS" >/dev/null 2>&1 || true
    log "stopped"
}
# Set only now, so a failed check above can't remove the containers of a stack that's
# already running
trap stop EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# start <name> <dir> <binary>: runs it in the background, its output in e2e/.stack/<name>.log
start() {
    (cd "$2" && exec "$3") >"$STATE/$1.log" 2>&1 &
    PIDS="$PIDS $!"
}
# the last lines of a process's log, then stop
failed() {
    tail -n 30 "$STATE/$1.log" >&2
    exit 1
}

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
# Redis keeps the router's queues, the engines' state and the backend's own keys
export REDIS_URL="redis://127.0.0.1:$REDIS_PORT"
export ROUTER_REDIS_URL="$REDIS_URL"
# the backend sends the engine's commands to the router
export ENGINE_URL="http://127.0.0.1:$ROUTER_PORT"
export CONSUMER_URL="http://127.0.0.1:$CONSUMER_PORT"

log "starting the router and the backend"
LISTEN_ADDR="127.0.0.1:$ROUTER_PORT" start router "$ROOT/trading_engine_router" \
    "$(bin trading_engine_router trading_engine_router)"
wait_until "The router" 30 port_open "$ROUTER_PORT" || failed router
# the backend creates the database's tables when it starts, which the consumer needs
start backend "$ROOT/backend" "$(bin backend backend)"
wait_until "The backend" 60 curl -fsS http://127.0.0.1:8000/api/v1/users || failed backend

log "starting the event consumer and an engine for each of $MARKETS"
LISTEN_ADDR="127.0.0.1:$CONSUMER_PORT" start consumer "$ROOT/backend" "$(bin backend consumer)"
wait_until "The consumer" 30 port_open "$CONSUMER_PORT" || failed consumer
ENGINES=""
for market in $MARKETS; do
    ENGINE_INSTANCE="$market" start "engine-$market" "$ROOT/tradingengine" \
        "$(bin tradingengine tradingengine)"
    ENGINES="$ENGINES $market:$!"
done
# an engine has no port to wait for (it takes its commands from Redis): check it stays up
sleep 1
for engine in $ENGINES; do
    kill -0 "${engine#*:}" 2>/dev/null || failed "engine-${engine%%:*}"
done

log "adding the test data"
node "$FRONTEND/e2e/seed.ts"
log "ready: the backend is on http://127.0.0.1:8000 (stop with Ctrl+C)"

# Stay up until stopped, or until a process stops by itself. `wait` returns as soon as a
# signal comes (a plain `sleep` would finish first, and bash would print "Terminated" when
# the signal ends it).
running() {
    local pid
    for pid in $PIDS; do kill -0 "$pid" 2>/dev/null || return 1; done
}
while running; do
    sleep 1 &
    wait $! || true
done
fail "a process stopped by itself (logs in e2e/.stack/)"
