#!/bin/sh
set -eu
cd "$(dirname "$0")"
minikube start --cpus=6 -m=10g

# minikube's docker driver doesn't hard-cap CPU, so enforce it
docker update --cpus=6 minikube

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

# Everything is served at https://<name>.localhost:8443 (Keycloak at keycloak.localhost). Port 8443
# is forwarded to the ingress controller, in the background, until this process is stopped
# (kill $(cat /tmp/transcendence-edge.pid)). Trust ~/transcendence-notes/local-ca.crt in your browser.
[ -f /tmp/transcendence-edge.pid ] && kill "$(cat /tmp/transcendence-edge.pid)" 2>/dev/null || true
nohup kubectl -n ingress-nginx port-forward svc/edge 8443:8443 >/tmp/transcendence-edge.log 2>&1 &
echo $! > /tmp/transcendence-edge.pid
