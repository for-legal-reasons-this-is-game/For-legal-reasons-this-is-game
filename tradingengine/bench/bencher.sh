#!/bin/sh
# Bencher, the dashboard for the trading engine's benchmarks. It keeps the result of every
# run, so each benchmark can be followed over time and per branch.
#
#   sh tradingengine/bench/bencher.sh up      start it: the dashboard is at http://localhost:3000
#   sh tradingengine/bench/bencher.sh run     run every benchmark and send the results to it
#   sh tradingengine/bench/bencher.sh run e2e     only some: engine, components, e2e
#   sh tradingengine/bench/bencher.sh down    stop it. the results stay in the bencher_data volume
#
# BENCH_ARGS goes to criterion, for example BENCH_ARGS=--quick for a fast, rougher run, or
# BENCH_ARGS=paths for only the benchmarks with `paths` in their name.
#
# `make bench-up`, `make bench` and `make bench-down` do the same.
#
# Only docker is needed: the server and the CLI that sends results both run in containers.
# The `e2e` benchmarks also need a Redis, and `run` starts one for them.
set -eu

# the CLI must have the same version as the server, so one version for all three images
VERSION=v0.6.19
API_PORT=6610
CONSOLE_PORT=3000
NETWORK=bencher
PROJECT=tradingengine
REDIS=bench-redis

ENGINE_DIR=$(cd "$(dirname "$0")/.." && pwd)
RESULTS="$ENGINE_DIR/target/bench-results"

up() {
    docker network inspect "$NETWORK" >/dev/null 2>&1 || docker network create "$NETWORK" >/dev/null
    docker volume create bencher_data >/dev/null
    if ! docker container inspect bencher_api >/dev/null 2>&1; then
        docker run -d --name bencher_api --network "$NETWORK" --restart unless-stopped \
            -p "127.0.0.1:$API_PORT:6610" \
            -v bencher_data:/var/lib/bencher/data \
            "ghcr.io/bencherdev/bencher-api:$VERSION" >/dev/null
    fi
    if ! docker container inspect bencher_console >/dev/null 2>&1; then
        # BENCHER_API_URL is where the browser reaches the API, INTERNAL_API_URL where the
        # console's own server does, inside the docker network
        docker run -d --name bencher_console --network "$NETWORK" --restart unless-stopped \
            -p "127.0.0.1:$CONSOLE_PORT:3000" \
            -e "BENCHER_API_URL=http://localhost:$API_PORT" \
            -e "INTERNAL_API_URL=http://bencher_api:6610" \
            "ghcr.io/bencherdev/bencher-console:$VERSION" >/dev/null
    fi
    docker start bencher_api bencher_console >/dev/null
    echo "Bencher is up: http://localhost:$CONSOLE_PORT (API on $API_PORT)"
}

down() {
    docker stop bencher_console bencher_api >/dev/null 2>&1 || true
    docker rm bencher_console bencher_api >/dev/null 2>&1 || true
    echo "Bencher is down. The results are kept in the bencher_data volume."
}

# Runs one benchmark target, then sends its output to Bencher. Every benchmark's name
# starts with its target, for example `components: book/remove/1000`.
run_one() {
    bench=$1
    mkdir -p "$RESULTS"
    output="$RESULTS/$bench.txt"
    echo "== cargo bench --bench $bench"
    # shellcheck disable=SC2086 # BENCH_ARGS is split on purpose
    (cd "$ENGINE_DIR" && cargo bench --bench "$bench" -- ${BENCH_ARGS:-}) | tee "$output"

    # the CLI runs in a container that can reach the API on this machine's localhost
    branch=$(git -C "$ENGINE_DIR" rev-parse --abbrev-ref HEAD)
    hash=$(git -C "$ENGINE_DIR" rev-parse HEAD)
    docker run --rm --network host -v "$RESULTS:/results:ro" \
        "ghcr.io/bencherdev/bencher:$VERSION" run \
        --host "http://localhost:$API_PORT" \
        --project "$PROJECT" \
        --branch "$branch" \
        --hash "$hash" \
        --testbed "$(hostname)" \
        --adapter rust_criterion \
        --benchmark-prefix "$bench: " \
        --file "/results/$bench.txt"

}

redis_up() {
    if ! docker container inspect "$REDIS" >/dev/null 2>&1; then
        docker run -d --rm --name "$REDIS" -p 127.0.0.1:6379:6379 redis:7-alpine >/dev/null
        STARTED_REDIS=1
        sleep 1
    fi
}

run() {
    curl -sf "http://localhost:$API_PORT/v0/server/version" >/dev/null \
        || { echo "Bencher isn't up: start it with \`$0 up\`"; exit 1; }
    benches=${*:-engine components e2e}
    STARTED_REDIS=0
    for bench in $benches; do
        [ "$bench" = e2e ] && redis_up
        run_one "$bench"
    done
    [ "$STARTED_REDIS" = 1 ] && docker stop "$REDIS" >/dev/null
    echo "Results: http://localhost:$CONSOLE_PORT/perf/$PROJECT"
}

command=${1:-}
[ $# -gt 0 ] && shift
case "$command" in
    up) up ;;
    down) down ;;
    run) run "$@" ;;
    *) echo "usage: $0 up | run [engine components e2e] | down"; exit 1 ;;
esac
