#!/usr/bin/env bash
set -euo pipefail

: "${GROUP:?GROUP is required}"
: "${COMMIT:?COMMIT is required}"

image="${GROUP}/carts"
docker push "$image:$COMMIT"
for tag in "$@"; do
    docker tag "$image:$COMMIT" "$image:$tag"
    docker push "$image:$tag"
done
