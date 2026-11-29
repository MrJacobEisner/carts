#!/usr/bin/env bash
# Replays the same request sequence against a carts instance and prints a
# normalised transcript (ids, timestamps and volatile headers masked).
# Usage: compat.sh http://localhost:18101 <customer-prefix>
set -u
B=$1; P=${2:-cmp}
J='Content-Type: application/json'
req() {
  echo "### ${*//$B/}"
  curl -s -i "$@" | tr -d "\r" | sed -E "s/^([A-Za-z-]+):/\L\1:/" \
    | grep -v -i -E '^(date|transfer-encoding|x-application-context|connection|content-length):' \
    | sed -E 's/"timestamp":[0-9]+/"timestamp":T/; s/"date":"[^"]+"/"date":D/g; s/[0-9a-f]{24}/OID/g; s/(PushbackInputStream@)[0-9a-f]+/\1X/g; s/^(HTTP\/1.1 [0-9]+).*/\1/; s/localhost:181[0-9][0-9]/HOST/g'
  echo
}
req $B/carts/$P-c1
req $B/carts/$P-c1/items
req -X POST -H "$J" -d '{"itemId":"abc","unitPrice":9.99}' $B/carts/$P-c1/items
req -X POST -H "$J" -d '{"itemId":"abc","unitPrice":9.99}' $B/carts/$P-c1/items
req -X POST -H "$J" -d '{"itemId":"def","unitPrice":1.5,"quantity":3,"id":"zzz-'$P'"}' $B/carts/$P-c1/items
req -X POST -H "$J" -d '{"itemId":"big","unitPrice":12345678.9}' $B/carts/$P-c1/items
req -X POST -H "$J" -d '{"unitPrice":1}' $B/carts/$P-c1/items
req -X POST -H "$J" -d '{"itemId":"x","quantity":"4","unitPrice":"2.5"}' $B/carts/$P-c1/items
req $B/carts/$P-c1/items
req $B/carts/$P-c1/items/abc
req $B/carts/$P-c1/items/nope
req -X PATCH -H "$J" -d '{"itemId":"abc","quantity":7}' $B/carts/$P-c1/items
req -X PATCH -H "$J" -d '{"itemId":"nope","quantity":7}' $B/carts/$P-c1/items
req -X DELETE $B/carts/$P-c1/items/def
req -X DELETE $B/carts/$P-c1/items/nope
req -X POST -H "$J" -d '{"itemId":"s1","unitPrice":2}' $B/carts/$P-sess/items
req "$B/carts/$P-c1/merge?sessionId=$P-sess"
req "$B/carts/$P-c1/merge"
req $B/carts/$P-c1/items
req $B/carts/$P-sess/items
req -X POST -d 'x' $B/carts/$P-c1/items
req -X POST -H "$J" -d '{"itemId":null}' $B/carts/$P-c1/items
req -X PUT $B/carts/$P-c1
req -X DELETE $B/carts/$P-c2
req -X DELETE $B/carts/$P-c1
req $B/carts/$P-c1/items
req $B/carts/$P-c1/
req $B/health
req $B/nothing
req $B/
