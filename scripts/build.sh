#!/usr/bin/env bash
set -euo pipefail

: "${GROUP:?GROUP is required}"
: "${COMMIT:?COMMIT is required}"

repo_dir=$(cd "$(dirname "$0")/.." && pwd)
docker build --tag "${GROUP}/carts:${COMMIT}" "$repo_dir"
