#!/usr/bin/env bash
set -euo pipefail

image=${1:-sock-shop-carts:test}
test_dir=$(cd "$(dirname "$0")" && pwd)
suffix="$$-$RANDOM"
network="carts-contract-$suffix"
mongo="carts-contract-db-$suffix"
carts="carts-contract-api-$suffix"

cleanup() {
    docker rm -f -v "$carts" "$mongo" >/dev/null 2>&1 || true
    docker network rm "$network" >/dev/null 2>&1 || true
}
trap cleanup EXIT

docker network create "$network" >/dev/null
docker run -d --name "$mongo" --network "$network" --network-alias carts-db mongo:7.0 >/dev/null
docker run -d --name "$carts" --network "$network" --publish 127.0.0.1::80 "$image" >/dev/null
endpoint="http://$(docker port "$carts" 80/tcp)"
export CARTS_TEST_PRODUCT=${CARTS_TEST_PRODUCT:-'{"id":"03fef6ac-1896-4ce8-bd69-b798f85c6e0b","price":99.99}'}

for attempt in $(seq 1 40); do
    if curl -fsS --max-time 3 "$endpoint/health" | python3 -c '
import json, sys
try:
    health = json.load(sys.stdin)["health"]
except (ValueError, KeyError):
    sys.exit(1)
sys.exit(not all(check["status"] == "OK" for check in health))
'; then
        break
    fi
    if [[ "$attempt" == 40 ]]; then
        docker logs "$carts"
        exit 1
    fi
    sleep 1
done

docker exec -e CARTS_TEST_PRODUCT "$mongo" mongosh data --quiet --eval '
const product = JSON.parse(process.env.CARTS_TEST_PRODUCT);
const item = ObjectId("650000000000000000000001");
db.item.insertOne({
    _id: item,
    _class: "works.weave.socks.cart.entities.Item",
    itemId: product.id,
    quantity: NumberInt(3),
    unitPrice: product.price
});
db.cart.insertOne({
    _id: ObjectId("650000000000000000000002"),
    _class: "works.weave.socks.cart.entities.Cart",
    customerId: "legacy",
    items: [DBRef("item", item)]
});
' >/dev/null

python3 "$test_dir/contract.py" "$endpoint"
docker restart "$carts" >/dev/null
endpoint="http://$(docker port "$carts" 80/tcp)"
python3 "$test_dir/contract.py" "$endpoint" --verify-restart
