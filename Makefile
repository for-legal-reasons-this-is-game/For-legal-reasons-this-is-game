# =============================================================================
#  For legal reasons this is game  -  one command for the whole Kubernetes stack
#
#    make             put it up (same as `make up`)
#    make down        put it down, keep all data
#    make clean       put it down AND delete the cluster: every database is wiped
#    make reset       clean, then up again on a fresh cluster
#
#    make bench-up    start the benchmark dashboard (Bencher) at http://localhost:3000
#    make bench       run the trading engine's benchmarks and send the results to it
#    make bench-down  stop the dashboard, keep its results
#
#  The site is served at https://localhost:8443 (Keycloak at keycloak.localhost).
# =============================================================================
SEED_STATE := $(HOME)/.cache/transcendence-seed.json
NAMESPACE := transcendence
IMAGES := backend consumer router tradingengine frontend
DEPLOYMENTS := backend consumer router frontend

.DEFAULT_GOAL := up
.PHONY: up down re clean fclean reset build redeploy logs ps seed demo \
        compile_tradingengine compile_backend compile_all bench-up bench bench-down

# --- stack -------------------------------------------------------------------

# Starts minikube, builds and loads the images and applies everything.
up:
	sh start.sh

# Stops the stack. The cluster and every database stay as they are for the next `make up`.
down:
	minikube stop

re: down up

# Rebuilds the images and restarts the services that use them. Use it after changing code
# while the stack is up (loading a new image does not restart a running pod).
build:
	sh backend/scripts/build-image.sh

redeploy: build
	for d in $(DEPLOYMENTS); do kubectl -n $(NAMESPACE) rollout restart deploy/$$d; done
	for d in $(DEPLOYMENTS); do kubectl -n $(NAMESPACE) rollout status deploy/$$d --timeout=180s; done

logs:
	kubectl -n $(NAMESPACE) logs -f -l 'app' --prefix --max-log-requests 20 --tail=20

ps:
	kubectl get pods -A

# Creates the markets and house orders in seed/prices.json. `make up` already does this.
seed:
	bash seed.sh

# Adds some players and has them trade on the seeded markets.
demo:
	bash demo.sh

# --- wiping ------------------------------------------------------------------

# Deletes the minikube cluster: Postgres, TigerBeetle, Redis, Keycloak and Infisical all go
# with it. .env and the built images on your machine stay. Ask first, unless YES=1.
clean:
	@if [ "$(YES)" != "1" ]; then \
		printf 'This deletes the cluster and ALL its data (databases, users, secrets). Continue? [y/N] '; \
		read answer; [ "$$answer" = "y" ] || { echo "Cancelled."; exit 1; }; \
	fi
	minikube delete
	rm -f $(SEED_STATE)

# clean, plus the images built on this machine.
fclean: clean
	-docker rmi $(addsuffix :latest,$(IMAGES))

reset: clean up

# --- local builds ------------------------------------------------------------

compile_tradingengine:
	cd tradingengine && nix develop -c cargo build

compile_backend:
	cd backend && nix develop -c cargo build

compile_all: compile_backend compile_tradingengine

# --- benchmarks --------------------------------------------------------------
# See tradingengine/bench/bencher.sh. `make bench BENCHES=e2e` runs only some of them
# (engine, components, e2e), and `make bench BENCH_ARGS=--quick` runs them faster, rougher.

bench-up:
	sh tradingengine/bench/bencher.sh up

bench:
	BENCH_ARGS="$(BENCH_ARGS)" sh tradingengine/bench/bencher.sh run $(BENCHES)

bench-down:
	sh tradingengine/bench/bencher.sh down
