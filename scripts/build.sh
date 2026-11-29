#!/usr/bin/env bash
# Build the Rust carts Docker image (multi-stage).
set -euo pipefail

export BUILD_VERSION="${BUILD_VERSION:-0.1.0}"
export BUILD_DATE
BUILD_DATE=$(date +%Y-%m-%dT%T%z)

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
CODE_DIR=$(cd "$SCRIPT_DIR/.." && pwd)

if [[ -z "${GROUP:-}" ]]; then
    echo "Cannot find GROUP env var"
    exit 1
fi

if [[ -z "${COMMIT:-}" ]]; then
    echo "Cannot find COMMIT env var"
    exit 1
fi

if [[ "$(uname)" == "Darwin" ]]; then
    DOCKER_CMD=docker
else
    if docker info >/dev/null 2>&1; then
        DOCKER_CMD=docker
    else
        DOCKER_CMD="sudo docker"
    fi
fi

REPO=${GROUP}/carts
echo "Building ${REPO}:${COMMIT} from ${CODE_DIR}"

$DOCKER_CMD build \
  --build-arg BUILD_VERSION="$BUILD_VERSION" \
  --build-arg BUILD_DATE="$BUILD_DATE" \
  --build-arg COMMIT="$COMMIT" \
  -f "$CODE_DIR/docker/carts/Dockerfile" \
  -t "${REPO}:${COMMIT}" \
  "$CODE_DIR"
