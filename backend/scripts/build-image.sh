#!/usr/bin/env bash
# Builds the backend, consumer, router, tradingengine and frontend images with local docker (which honours the
# Dockerfile.dockerignore files), then loads them into minikube. Run from anywhere.
# (`minikube image build` tars the whole repo, incl. ~8 GB of target/ dirs, into /tmp.)
set -eu
cd "$(dirname "$0")/../.."
docker build -f backend/Dockerfile -t backend:latest .
docker build -f backend/consumer/Dockerfile -t consumer:latest .
docker build -f trading_engine_router/Dockerfile -t router:latest .
docker build -f tradingengine/Dockerfile -t tradingengine:latest .
docker build -t frontend:latest frontend
minikube image load backend:latest
minikube image load consumer:latest
minikube image load router:latest
minikube image load tradingengine:latest
minikube image load frontend:latest
