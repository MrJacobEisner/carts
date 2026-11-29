#!/usr/bin/env bash
#
# Builds the carts Docker image as ${GROUP}/carts:${COMMIT}.
# The Rust build (including `cargo test`-independent compilation) happens
# inside the multi-stage Dockerfile; no local toolchain is required.
#
# Optional:
#   DOCKER_BUILD_ARGS   extra arguments for `docker build` (e.g. proxy
#                       settings: "--network host --build-arg HTTPS_PROXY=...
#                       --secret id=ca,src=/path/ca.crt")

set -ev

export BUILD_VERSION="0.5.0"
export BUILD_DATE=`date +%Y-%m-%dT%T%z`

SCRIPT_DIR=$(dirname "$0")

if [[ -z "$GROUP" ]] ; then
    echo "Cannot find GROUP env var"
    exit 1
fi

if [[ -z "$COMMIT" ]] ; then
    echo "Cannot find COMMIT env var"
    exit 1
fi

if [[ "$(uname)" == "Darwin" ]] || docker info >/dev/null 2>&1; then
    DOCKER_CMD=docker
else
    DOCKER_CMD="sudo docker"
fi
CODE_DIR=$(cd $SCRIPT_DIR/..; pwd)
echo $CODE_DIR

REPO=${GROUP}/carts
DOCKER_BUILDKIT=1 $DOCKER_CMD build \
  --build-arg BUILD_VERSION=$BUILD_VERSION \
  --build-arg BUILD_DATE=$BUILD_DATE \
  --build-arg COMMIT=$COMMIT \
  ${DOCKER_BUILD_ARGS} \
  -t ${REPO}:${COMMIT} $CODE_DIR
