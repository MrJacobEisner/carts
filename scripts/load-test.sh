#!/usr/bin/env bash
# Load-test the carts service (hey) against a Mongo-backed instance.
# Seeds several customers/items first so traffic hits real cart data.
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$SCRIPT_DIR/.." && pwd)
BASE_URL="${BASE_URL:-http://127.0.0.1:8081}"
OUT="${OUT:-/opt/cursor/artifacts/carts-load-test.txt}"
HEY="${HEY:-hey}"
N="${N:-2000}"
C="${C:-50}"

mkdir -p "$(dirname "$OUT")"

echo "==> Seeding carts at ${BASE_URL}"
CUSTOMERS=(alice bob carol dave eve frank grace heidi)
ITEMS=(
  '03fef6ac-1896-4ce8-bd69-b798f85c6e0b'
  '819e1fbf-8b7e-4f6d-811f-693534916a8b'
  'zzz4f044-b040-410d-8ead-4de0446aec7e'
  '3395a43e-2d88-40d9-b920-9c0b0b0b0b0b'
)

for cust in "${CUSTOMERS[@]}"; do
  curl -sf -X DELETE "${BASE_URL}/carts/load-${cust}" >/dev/null || true
  # create cart
  curl -sf "${BASE_URL}/carts/load-${cust}" >/dev/null
  for item in "${ITEMS[@]}"; do
    price=$(awk -v min=5 -v max=100 'BEGIN{srand(); print min+rand()*(max-min)}')
    curl -sf -X POST "${BASE_URL}/carts/load-${cust}/items" \
      -H 'Content-Type: application/json' \
      -d "{\"itemId\":\"${item}\",\"quantity\":2,\"unitPrice\":${price}}" >/dev/null
  done
done

echo "==> Verifying seeded data"
curl -sf "${BASE_URL}/carts/load-alice/items" | head -c 200
echo
curl -sf "${BASE_URL}/health"
echo

{
  echo "carts Rust load test"
  echo "base_url=${BASE_URL}"
  echo "date=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "hey -n ${N} -c ${C}"
  echo
  echo "===== GET /carts/load-alice ====="
  "${HEY}" -n "${N}" -c "${C}" "${BASE_URL}/carts/load-alice"
  echo
  echo "===== GET /carts/load-alice/items ====="
  "${HEY}" -n "${N}" -c "${C}" "${BASE_URL}/carts/load-alice/items"
  echo
  echo "===== POST /carts/load-bob/items ====="
  "${HEY}" -n 500 -c 25 -m POST \
    -H 'Content-Type: application/json' \
    -d '{"itemId":"03fef6ac-1896-4ce8-bd69-b798f85c6e0b","quantity":1,"unitPrice":99.99}' \
    "${BASE_URL}/carts/load-bob/items"
  echo
  echo "===== GET /health ====="
  "${HEY}" -n 500 -c 25 "${BASE_URL}/health"
} | tee "${OUT}"

echo "==> Wrote results to ${OUT}"
