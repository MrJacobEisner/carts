# carts

A microservices-demo service that provides shopping carts for users of the
[Sock Shop](https://github.com/MrJacobEisner/microservices-demo).

The service is written in Rust ([axum](https://github.com/tokio-rs/axum) + tokio) and is a
drop-in replacement for the original Spring Boot implementation (`weaveworksdemos/carts`):
same port, routes, status codes, JSON shapes, MongoDB documents (`data.cart` / `data.item`
with `@DBRef`-style links) and `/health` + `/metrics` endpoints.

# API

See the [API spec](api-spec/carts.json).

| Method | Path | Response |
| --- | --- | --- |
| GET | `/carts/{customerId}` | `200 {"customerId": ...}` (creates an empty cart if needed) |
| DELETE | `/carts/{customerId}` | `202` |
| GET | `/carts/{customerId}/merge?sessionId={sessionId}` | `202`, moves the session cart's items into the customer's cart |
| GET | `/carts/{customerId}/items` | `200 [{"id","itemId","quantity","unitPrice"}]` |
| POST | `/carts/{customerId}/items` | `201` item (increments quantity if the `itemId` is already in the cart) |
| PATCH | `/carts/{customerId}/items` | `202`, sets the quantity of an item |
| GET | `/carts/{customerId}/items/{itemId}` | `200` item |
| DELETE | `/carts/{customerId}/items/{itemId}` | `202` |
| GET/POST | `/items`, GET/PUT/PATCH/DELETE `/items/{id}`, GET `/`, `/profile` | Spring Data REST (HAL) item repository |
| GET | `/health` | `200 {"health":[{"service":"carts",...},{"service":"carts-db",...}]}` |
| GET | `/metrics` | Prometheus metrics (`request_duration_seconds` histogram) |

Errors use Spring Boot's error body (`timestamp`, `status`, `error`, `exception`, `message`, `path`).

# Configuration

| Setting | Flag | Environment | Default |
| --- | --- | --- | --- |
| HTTP port | `--port=80` | `PORT` / `port` | `8081` (the image passes `--port=80`) |
| MongoDB host | `--db=carts-db[:27017]` | `DB` / `db` | `carts-db:27017` |
| MongoDB URI | `--spring.data.mongodb.uri=mongodb://host:27017/data` | `MONGO_URI` | `mongodb://carts-db:27017/data` |
| Log level | | `RUST_LOG` | `info` |

MongoDB 3.4 (used by the Sock Shop deployments) and newer are supported; the service ships a small
wire-protocol client because the official Rust driver requires MongoDB 3.6+.

# Build

```
cargo build --release
```

## Docker

```
docker build -t weaveworksdemos/carts .
```

or `GROUP=weaveworksdemos COMMIT=test ./scripts/build.sh`.

# Test

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The MongoDB integration tests run when `CARTS_TEST_MONGO` points at a server, e.g.:

```
docker run -d -p 27017:27017 mongo:3.4
CARTS_TEST_MONGO=localhost:27017 cargo test
```

# Run

```
cargo run -- --port=8081 --db=localhost
```

# Check

`curl http://localhost:8081/health`

# Use

`curl http://localhost:8081/carts/1/items`

# Push

`GROUP=weaveworksdemos COMMIT=test ./scripts/push.sh`
