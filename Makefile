# =============================================================================
#  For legal reasons this is game  -  one command for the whole Kubernetes stack
#
#    make             put it up (same as `make up`)
#    make down        put it down, keep all data
#    make clean       put it down AND delete the cluster: every database is wiped
#    make reset       clean, then up again on a fresh cluster
#
#  The site is served at https://localhost:8443 (Keycloak at keycloak.localhost).
# =============================================================================
DEMO_STATE := $(HOME)/.cache/transcendence-demo.json
SEED_STATE := $(HOME)/.cache/transcendence-seed.json
NAMESPACE := transcendence
IMAGES := backend consumer router tradingengine frontend
DEPLOYMENTS := backend consumer router frontend

.DEFAULT_GOAL := up
.PHONY: up down re clean fclean reset build redeploy logs ps seed demo \
        compile_tradingengine compile_backend compile_all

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

# Fills the running stack with players, markets and trades, to have something to look at.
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
	rm -f $(DEMO_STATE) $(SEED_STATE)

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
