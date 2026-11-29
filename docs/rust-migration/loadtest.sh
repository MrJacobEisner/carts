#!/usr/bin/env bash
# Load test of one carts implementation with apache bench.
# Usage: loadtest.sh <image> <label> [java-opts]
# Runs the image as rc-carts-lt (cpus=1, memory=512m, compose security flags)
# on network rc-carts-net against a freshly dropped mongo:4.4 (rc-carts-db),
# seeds carts with real catalogue items / customer ids, then runs:
#   READ : GET  /carts/{customer}/items  (3 items)          c=25, 30s
#   WRITE: POST /carts/{customer}/items  (add real item)   c=25, 30s
# Note: ab counts responses whose length differs from the first one as
# "Failed (Length)"; on WRITE the quantity in the body grows, so those are not
# errors. Real errors show up as "Non-2xx responses" or Connect/Receive/Exceptions.
set -eu
IMG=$1; LABEL=$2; JOPTS=${3:-}
PORT=18150; B=http://localhost:$PORT; C=25; T=30
OUT=$(dirname "$0")/loadtest-$LABEL.txt
CATALOGUE=${CATALOGUE:-http://localhost:3000/catalogue}
docker rm -f rc-carts-lt >/dev/null 2>&1 || true
docker exec rc-carts-db mongo data --quiet --eval 'db.dropDatabase()' >/dev/null
docker run -d --name rc-carts-lt --network rc-carts-net -p $PORT:80 --cpus=1 --memory=512m \
  --cap-drop all --cap-add NET_BIND_SERVICE --read-only --tmpfs /tmp:rw,noexec,nosuid \
  ${JOPTS:+-e "JAVA_OPTS=$JOPTS"} "$IMG" >/dev/null
for i in $(seq 1 120); do curl -sf $B/health >/dev/null && break; sleep 1; done
mem() { docker stats --no-stream --format '{{.MemUsage}}' rc-carts-lt | cut -d/ -f1; }
# Real data: catalogue items and customer ids from the running stack.
mapfile -t ITEMS < <(curl -s "$CATALOGUE" | jq -c '.[] | {itemId:.id, unitPrice:.price}')
CUSTOMERS=(57a98d98e4b00679b4a830af 57a98d98e4b00679b4a830b2 57a98d98e4b00679b4a830b5)
for c in "${CUSTOMERS[@]}"; do for it in "${ITEMS[@]:0:3}"; do
  curl -s -o /dev/null -XPOST -H 'Content-Type: application/json' -d "$it" $B/carts/$c/items; done; done
echo "${ITEMS[3]}" > /tmp/rc-carts-item.json
# Warm-up (JIT for Java), not recorded.
ab -q -c $C -t 10 $B/carts/${CUSTOMERS[0]}/items >/dev/null 2>&1
{
echo "# $LABEL ($IMG) cpus=1 memory=512m c=$C t=${T}s"
echo "idle memory after warm-up: $(mem)"
echo "items in read cart: $(curl -s $B/carts/${CUSTOMERS[0]}/items | jq length)"
( sleep 15; echo "READ  memory under load: $(mem)" > /tmp/rc-carts-mem ) &
echo "## READ GET /carts/${CUSTOMERS[0]}/items"
ab -c $C -t $T -n 10000000 $B/carts/${CUSTOMERS[0]}/items 2>&1 | grep -E 'Complete requests|Failed requests|Connect: |Non-2xx|Requests per second|Time per request.*mean\)|^ +(50|90|95|99|100)%'
wait; cat /tmp/rc-carts-mem
( sleep 15; echo "WRITE memory under load: $(mem)" > /tmp/rc-carts-mem ) &
echo "## WRITE POST /carts/${CUSTOMERS[1]}/items $(cat /tmp/rc-carts-item.json)"
ab -c $C -t $T -n 10000000 -p /tmp/rc-carts-item.json -T application/json $B/carts/${CUSTOMERS[1]}/items 2>&1 | grep -E 'Complete requests|Failed requests|Connect: |Non-2xx|Requests per second|Time per request.*mean\)|^ +(50|90|95|99|100)%'
wait; cat /tmp/rc-carts-mem
echo "final quantity of written item: $(curl -s $B/carts/${CUSTOMERS[1]}/items | jq -c '[.[] | {itemId,quantity}]')"
echo "memory after test: $(mem)"
} | tee "$OUT"
docker rm -f rc-carts-lt >/dev/null
