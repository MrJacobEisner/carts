# carts

Sock Shop carts microservice, implemented in Rust (axum + tokio). Drop-in replacement
for the original Java/Spring Boot service: same HTTP API, same MongoDB database layout,
same Prometheus metrics. See `api-spec/` for the OpenAPI spec and
[docs/migration/README.md](docs/migration/README.md) for compatibility and load-test evidence.

## API

| Method | Path | Status | Description |
|---|---|---|---|
| GET | `/carts/{customerId}` | 200 | Get cart (created empty if missing) |
| DELETE | `/carts/{customerId}` | 202 | Delete cart |
| GET | `/carts/{customerId}/merge?sessionId=` | 202 | Append session cart items, delete session cart |
| GET | `/carts/{customerId}/items` | 200 | List items |
| POST | `/carts/{customerId}/items` | 201 | Add item (increments quantity if `itemId` already in cart) |
| PATCH | `/carts/{customerId}/items` | 202 | Set quantity of an item |
| GET | `/carts/{customerId}/items/{itemId}` | 200 | Get one item |
| DELETE | `/carts/{customerId}/items/{itemId}` | 202 | Remove item from cart |
| GET | `/health` | 200 | Health of `carts` and `carts-db` |
| GET | `/metrics` | 200 | Prometheus text format |

## Configuration (environment variables)

| Variable | Default | Description |
|---|---|---|
| `PORT` | `80` | Listen port (`port` also accepted, as in the Java config) |
| `MONGO_HOST` | `carts-db` | MongoDB host (`db` also accepted, as in the Java config) |
| `MONGO_PORT` | `27017` | MongoDB port |
| `MONGO_DATABASE` | `data` | Database name |
| `MONGO_MAX_CONNECTIONS` | `64` | Connection pool size |
| `MONGO_TIMEOUT_MS` | `10000` | Per-operation timeout |
| `RUST_LOG` | `info` | Log filter (e.g. `debug`) |

Any MongoDB server version works, including the mongo:3.4 used by the Sock Shop stack
(the client negotiates OP_QUERY vs OP_MSG per connection).

## Build

```sh
cargo build --release          # binary: target/release/carts
docker build -t sockshop-rs/carts:dev .   # ~121 MB runtime image, non-root, setcap for :80
```

## Run

```sh
# standalone (needs a MongoDB, any version)
docker run -d --name carts-db mongo:3.4
cargo run                            # or: MONGO_HOST=localhost ./target/release/carts

# in the Sock Shop compose stack (drop-in for the weaveworksdemos/carts service)
docker run -d --name carts --network <stack-net> --read-only \
  --cap-drop all --cap-add NET_BIND_SERVICE sockshop-rs/carts:dev
curl http://localhost/health
```

## Test

```sh
cargo test                                          # unit + API tests (in-memory store)
docker run -d --name carts-test-db -p 27017:27017 mongo:3.4
CARTS_TEST_MONGO=127.0.0.1:27017 cargo test         # also runs the MongoDB-backed tests
cargo clippy --all-targets -- -D warnings
```
