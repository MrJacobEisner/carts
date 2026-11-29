# carts

Sock Shop shopping-cart microservice.

> **Note:** This service has been rewritten in **Rust** (axum + mongodb + tokio).
> The previous Java/Spring Boot sources remain under `src/main/java` and `pom.xml`
> for historical reference only — they are no longer built or shipped.

[![Build Status](https://travis-ci.org/microservices-demo/carts.svg?branch=master)](https://travis-ci.org/microservices-demo/carts)

# API

| Method | Path | Behavior |
|--------|------|----------|
| GET | `/carts/{customerId}` | Get or create cart |
| DELETE | `/carts/{customerId}` | Delete cart (`202`) |
| GET | `/carts/{customerId}/merge?sessionId=` | Merge session cart into customer (`202`) |
| GET | `/carts/{customerId}/items` | List items |
| GET | `/carts/{customerId}/items/{itemId}` | Get one item |
| POST | `/carts/{customerId}/items` | Add item or +1 qty (`201`) |
| PATCH | `/carts/{customerId}/items` | Update item qty/price (`202`) |
| DELETE | `/carts/{customerId}/items/{itemId}` | Remove item (`202`) |
| GET | `/health` | App + Mongo status |
| GET | `/metrics` | Prometheus-style metrics |

JSON cart shape: `{ "customerId", "items": [{ "id", "itemId", "quantity", "unitPrice" }] }`

OpenAPI sketches live under [`api-spec/`](api-spec/).

# Configuration

| Flag / env | Default | Meaning |
|------------|---------|---------|
| `--port` / `port` | `8081` | Listen port (Docker entrypoint uses `--port=80`) |
| `--db` / `db` | `carts-db` | MongoDB hostname |
| `--mongodb-uri` / `MONGODB_URI` | `mongodb://{db}:27017/data` | Full URI override |

`JAVA_OPTS` and zipkin-related Spring flags are ignored for Compose compatibility.

**MongoDB version:** the Rust `mongodb` driver requires **MongoDB 4.2+** (4.4 recommended).
The legacy Java service ran against MongoDB 3.4; bump the `carts-db` image when deploying this rewrite.

# Build (Rust)

```bash
cargo build --release
```

# Run locally

Start MongoDB (example):

```bash
docker run -d --name carts-db -p 27017:27017 mongo:4.4
```

```bash
MONGODB_URI=mongodb://127.0.0.1:27017/data cargo run -- --port=8081 --db=127.0.0.1
# or
cargo run -- --port=8081 --mongodb-uri=mongodb://127.0.0.1:27017/data
```

Check:

```bash
curl http://localhost:8081/health
```

# Docker

Multi-stage image (listens on port **80**, hostname `carts`, expects `carts-db`):

```bash
docker build -t carts:rust .
docker run --rm --network sockshop -e db=carts-db -p 8081:80 carts:rust
```

Or via the legacy helper (builds `docker/carts` image):

```bash
GROUP=weaveworksdemos COMMIT=$(git rev-parse --short HEAD) ./scripts/build.sh
```

# Test

Unit + Mongo integration tests:

```bash
MONGODB_URI=mongodb://127.0.0.1:27017/data cargo test
```

Load test (requires a running service + [`hey`](https://github.com/rakyll/hey)):

```bash
./scripts/load-test.sh
# BASE_URL=http://127.0.0.1:8081 OUT=/opt/cursor/artifacts/carts-load-test.txt ./scripts/load-test.sh
```

# Java (legacy)

`pom.xml` and `src/main/java` are retained for reference. Prefer the Rust binary above.
