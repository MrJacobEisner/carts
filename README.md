# carts

A microservices-demo (Sock Shop) service that provides shopping carts for users.

This is a Rust port (axum + tokio) of the original Java/Spring Boot service. It
keeps the same HTTP contract and reads and writes the same MongoDB documents,
so it is a drop-in replacement for `weaveworksdemos/carts` and can share a
`carts-db` with it.

# API

The API spec is in [`api-spec/carts.json`](api-spec/carts.json).

| Method | Path                                          | Status | Body                                   |
|--------|-----------------------------------------------|--------|----------------------------------------|
| GET    | `/carts/{customerId}`                         | 200    | `{"customerId": "..."}` (creates cart) |
| DELETE | `/carts/{customerId}`                         | 202    | empty                                  |
| GET    | `/carts/{customerId}/merge?sessionId={id}`    | 202    | empty (400 without `sessionId`)        |
| GET    | `/carts/{customerId}/items`                   | 200    | `[{"id","itemId","quantity","unitPrice"}, ...]` |
| POST   | `/carts/{customerId}/items` (JSON)            | 201    | the added item                         |
| PATCH  | `/carts/{customerId}/items` (JSON)            | 202    | empty                                  |
| GET    | `/carts/{customerId}/items/{itemId}`          | 200    | the item (500 if not in the cart)      |
| DELETE | `/carts/{customerId}/items/{itemId}`          | 202    | empty (500 if not in the cart)         |
| GET    | `/health`                                     | 200    | `{"health":[{"service":"carts",...},{"service":"carts-db",...}]}` |
| GET    | `/metrics`                                    | 200    | Prometheus text format                 |

Errors use the Spring Boot error body the Java service produced:
`{"timestamp": <ms>, "status": 500, "error": "Internal Server Error", "exception": "...", "message": "...", "path": "..."}`.

`/metrics` exports `request_duration_seconds` (histogram, labels `service`,
`method`, `route`, `path`, `status_code`) plus `process_*` metrics.

## Storage

Database `data`, collections `cart` and `item`, in the Spring Data layout:

```
cart: { _id: ObjectId, _class: "works.weave.socks.cart.entities.Cart",
        customerId: "...", items: [ DBRef("item", <item _id>), ... ] }
item: { _id: ObjectId, _class: "works.weave.socks.cart.entities.Item",
        itemId: "...", quantity: <int32>, unitPrice: <double> }
```

### MongoDB versions

The official Rust MongoDB driver only speaks `OP_MSG` (MongoDB 3.6+), but the
Sock Shop deployments run `mongo:3.4`. This service therefore ships a small
built-in client (`src/mongo`) that negotiates the protocol on connect: legacy
`OP_QUERY` for MongoDB 3.4 and `OP_MSG` for 3.6 and newer. It is tested against
`mongo:3.4` and `mongo:7`. It supports a single unauthenticated, non-TLS server
(which is how `carts-db` is deployed).

## Differences from the Java service

Everything the front-end and orders services use is unchanged (see
[`docs/verification.md`](docs/verification.md) for a side-by-side comparison
with `weaveworksdemos/carts:0.4.8`). Known differences:

* The Spring Data REST endpoints the Java service exposed by accident (`/`,
  `/items`, `/items/{id}`, `/profile`, the HAL browser) are not provided; unknown
  paths return the Spring-style 404 body.
* `OPTIONS` requests get 405 (Spring answered 200 with an `Allow` header), and
  the `Accept` header is not negotiated (Spring returned 406 for e.g.
  `Accept: application/hal+json`); responses are always JSON.
* For malformed JSON bodies the 400 response has the same fields and
  `exception`, but the `message` text comes from serde_json, not Jackson.
* Metrics: no JVM/Spring metrics (`process_*` instead); `request_duration_seconds`
  uses the real route templates (the Java image reported Spring Data REST
  patterns like `/{repository}/{id}/{property}`), has an extra `path` label equal
  to `route`, and also counts 4xx/5xx responses of matched routes.
* No Zipkin tracing (it was disabled by default in the Java service); `JAVA_OPTS`
  is ignored, and unknown `--name=value` arguments are logged and ignored.
* No `X-Application-Context` response header.

# Configuration

| Environment  | Flag              | Default    | Meaning                                  |
|--------------|-------------------|------------|------------------------------------------|
| `PORT`       | `--port=N`        | `80`       | HTTP listen port                         |
| `MONGO_URI`  | `--mongo-uri=URI` | unset      | `mongodb://host[:port][/db][?serverSelectionTimeoutMS=ms]`; wins over `MONGO_HOST` |
| `MONGO_HOST` | `--db=HOST`       | `carts-db` | Mongo host, optionally `host:port`       |
| `MONGO_DB`   |                   | `data`     | database name (when not given in the URI)|
| `RUST_LOG`   |                   | `info`     | log filter, e.g. `carts=debug`           |

`--port` and `--db` are the property names the Java service accepted.

# Build

Requires Rust 1.97 (pinned in `rust-toolchain.toml`).

```sh
cargo build --release
```

## Docker

```sh
docker build -t weaveworksdemos/carts .
# or, as CI does:
GROUP=weaveworksdemos COMMIT=test ./scripts/build.sh
```

The image runs as uid 10001 with a read-only friendly binary that has
`cap_net_bind_service` so it can bind port 80 (deployments drop all other
capabilities). Behind a TLS-intercepting proxy see the comment at the top of the
`Dockerfile` (proxy build args and an optional `ca` build secret).

# Test

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Integration tests against a real MongoDB run when `MONGO_TEST_URI` is set
(each test uses and drops its own database):

```sh
docker run -d --name carts-test-mongo -p 27017:27017 mongo:3.4
MONGO_TEST_URI=mongodb://127.0.0.1:27017 cargo test
```

# Run

```sh
docker run -d --name carts-db mongo:3.4
docker run -d --name carts --link carts-db -p 8081:80 weaveworksdemos/carts
# or locally
MONGO_HOST=localhost:27017 PORT=8081 cargo run --release
```

# Check

`curl http://localhost:8081/health`

# Use

```sh
curl -X POST -H 'Content-Type: application/json' \
  -d '{"itemId":"03fef6ac-1896-4ce8-bd69-b798f85c6e0b","unitPrice":99.99}' \
  http://localhost:8081/carts/1/items
curl http://localhost:8081/carts/1/items
```

# Push

`GROUP=weaveworksdemos COMMIT=test ./scripts/push.sh`
