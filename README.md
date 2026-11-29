# carts

A microservices-demo (Sock Shop) service that provides shopping carts for users.

This is a Rust (axum + MongoDB driver) drop-in replacement for the original
Java/Spring Boot service: same HTTP routes, status codes, JSON shapes, error
bodies and MongoDB document layout (`cart`/`item` collections, `_class`
fields, `DBRef` item references), so the Java and Rust versions can read each
other's data. See [docs/rust-migration](docs/rust-migration/README.md) for the
compatibility and load-test evidence.

# API

| Method | Path | Status | Notes |
|---|---|---|---|
| GET | `/carts/{customerId}` | 200 | `{"customerId":".."}`; creates the cart if missing |
| DELETE | `/carts/{customerId}` | 202 | |
| GET | `/carts/{customerId}/merge?sessionId=..` | 202 | moves the session cart's items into the customer cart |
| GET | `/carts/{customerId}/items` | 200 | `[{"id","itemId","quantity","unitPrice"}]` |
| POST | `/carts/{customerId}/items` | 201 | adds the item, or increments quantity if already present |
| PATCH | `/carts/{customerId}/items` | 202 | sets the quantity of an item in the cart |
| GET | `/carts/{customerId}/items/{itemId}` | 200 | 500 if not in cart (as Java) |
| DELETE | `/carts/{customerId}/items/{itemId}` | 202 | 500 if not in cart (as Java) |
| GET | `/health` | 200 | app + database status |
| GET | `/metrics` | 200 | Prometheus text (`request_duration_seconds`, `process_*`) |
| GET | `/`, `/items`, `/items/{id}` | 200 | read-only Spring Data REST style HAL views |

API spec: [api-spec/cart.json](api-spec/cart.json).

# Configuration

| Setting | Argument | Env | Default |
|---|---|---|---|
| HTTP port | `--port=N` | `PORT` | `80` |
| MongoDB host | `--db=host` | `DB` | `carts-db` |
| MongoDB port | `--db-port=N` | `DB_PORT` | `27017` |
| Database name | `--db-name=name` | `DB_NAME` | `data` |
| Log level | | `RUST_LOG` | `info` |

Requires MongoDB >= 3.6 (tested with mongo:4.4).

# Build

    cargo build --release

## Docker

    docker build -t weaveworksdemos/carts .

The image runs as an unprivileged user; the binary has the
`cap_net_bind_service` file capability so it binds port 80 under
`cap_drop: [all]`, `cap_add: [NET_BIND_SERVICE]`, `read_only: true`.

# Test

    cargo fmt --check && cargo clippy --all-targets -- -D warnings
    cargo test                      # unit + route tests (in-memory store)

MongoDB integration tests run when `CARTS_TEST_MONGO_HOST` is set:

    docker run -d --name carts-test-db -p 27017:27017 mongo:4.4
    CARTS_TEST_MONGO_HOST=localhost cargo test

# Run

    docker run -d --name carts-db mongo:4.4
    cargo run -- --port=8081 --db=localhost

# Check

    curl http://localhost:8081/health
