#!/bin/sh
set -eu
cd "$(dirname "$0")"
# --ports publishes https://localhost:8443 on this machine to the "edge" Service's node port. Docker
# can only do that when it creates the node, so a cluster made without it has to be recreated.
minikube start --cpus=6 -m=10g --ports=127.0.0.1:8443:30443
if ! docker port minikube 30443/tcp 2>/dev/null | grep -q ':8443$'; then
  echo "This cluster doesn't publish port 8443. Recreate it with: make reset (deletes its data)" >&2
  exit 1
fi

# minikube's docker driver doesn't hard-cap CPU, so enforce it
docker update --cpus=6 minikube

# Trading engines exit on purpose when their turn ends, and by default the kubelet waits longer and
# longer (up to 5 minutes) to restart a container that keeps exiting, leaving engine slots empty.
# Cap that wait at 1s (it applies to every pod on the node). minikube has no start flag for it.
docker exec minikube sh -c '
  config=/var/lib/kubelet/config.yaml
  grep -q "maxContainerRestartPeriod: 1s" $config && exit 0
  sed -i "s/^crashLoopBackOff: {}$/crashLoopBackOff:\n  maxContainerRestartPeriod: 1s/" $config
  grep -q "maxContainerRestartPeriod: 1s" $config && systemctl restart kubelet
' || { echo "Couldn't set the kubelet's restart delay in the minikube node" >&2; exit 1; }

# On some hosts the node's DNS (the host resolver, reached through the docker network's gateway)
# doesn't answer, so the node can't pull images and never becomes ready. If it can't resolve a
# registry, point the node at a public resolver (NODE_DNS, default 1.1.1.1). Only the minikube
# container changes.
if ! docker exec minikube getent hosts registry-1.docker.io >/dev/null 2>&1; then
  echo "minikube node can't resolve DNS, using ${NODE_DNS:-1.1.1.1}"
  docker exec minikube sh -c "echo 'nameserver ${NODE_DNS:-1.1.1.1}' > /etc/resolv.conf"
  # pods stuck on the failed pulls would only retry after a long backoff
  kubectl -n kube-system delete pod -l app=kindnet --ignore-not-found
fi

# the ingress controller Keycloak is served through
minikube addons enable ingress
kubectl -n ingress-nginx rollout status deploy/ingress-nginx-controller --timeout=300s
sh backend/scripts/build-image.sh

# Infisical, its operator, and its secrets from the root .env. The operator then writes
# backend-secrets from them (backend/k8s/infisical-secret.yaml).
[ -f .env ] || cp .env.example .env
bash infisical/seed.sh

# Keycloak with HTTPS, and the CA the backend trusts (backend/k8s/deployment.yaml mounts it)
bash keycloak/setup.sh

kubectl apply -f k8s/ -R
kubectl apply -f backend/k8s/ -R
kubectl apply -f trading_engine_router/k8s/ -R
kubectl apply -f frontend/k8s/ -R
kubectl apply -f tigerbeetle/ -R

# KEDA scales the trading engine (tradingengine/k8s/scaledobject.yaml), so its CRDs must exist first
kubectl apply --server-side -f https://github.com/kedacore/keda/releases/download/v2.21.1/keda-2.21.1.yaml
kubectl -n keda rollout status deploy/keda-operator --timeout=300s
kubectl apply -f tradingengine/k8s/ -R

# Everything is served at https://<name>.localhost:8443 (Keycloak at keycloak.localhost): docker
# publishes that port into the node (see `minikube start` above and keycloak/minikube/edge.yaml).
# Trust ~/transcendence-notes/local-ca.crt in your browser.

# Markets, prices and house orders, so there is something to trade on from the start
for d in backend consumer router; do kubectl -n transcendence rollout status deploy/$d --timeout=300s; done
bash seed.sh || echo "Seeding did not finish; run: make seed"
echo "The passwords to log in with are in .env (E2E_ADMIN_PASSWORD, E2E_USER_PASSWORD, PLAYER_PASSWORD)"
