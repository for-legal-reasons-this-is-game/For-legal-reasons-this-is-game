#!/usr/bin/env bash
# Builds the backend, consumer and tradingengine images with local docker (which honours the
# Dockerfile.dockerignore files), then loads them into minikube. Run from anywhere.
# (`minikube image build` tars the whole repo, incl. ~8 GB of target/ dirs, into /tmp.)
set -eu
cd "$(dirname "$0")/../.."
docker build -f backend/Dockerfile -t backend:latest .
docker build -f backend/consumer/Dockerfile -t consumer:latest .
docker build -f tradingengine/Dockerfile -t tradingengine:latest .
minikube image load backend:latest
minikube image load consumer:latest
minikube image load tradingengine:latest
