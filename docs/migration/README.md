# Migration evidence: carts Java (Spring Boot) -> Rust

Date: 2026-11-29. Baseline: `weaveworksdemos/carts:0.4.8` (Java 8 / Spring Boot), mongo:3.4.
Rust service: image `sockshop-rs/carts:dev`, axum 0.8 + tokio, custom minimal MongoDB wire client.

## Why a custom MongoDB client

The official Rust `mongodb` driver (both 2.8.2 and 3.10.2) cannot talk to mongo:3.4:
it only speaks OP_MSG, which servers with maxWireVersion < 6 reject
(`Assertion: 34348 cannot translate opcode 2013`, verified against mongo:3.4.24).
`src/wire.rs` therefore implements the small part of the wire protocol the service needs
and negotiates per connection: OP_QUERY `$cmd` for servers < 3.6, OP_MSG for >= 3.6
(also verified against mongo:7). Same database (`data`), collections (`cart`, `item`),
`_class` fields, DBRef layout and BSON types (int32 quantity, double unitPrice, ObjectId ids)
as Spring Data, so existing data stays readable and Rust-written data stays readable by Java.

## Tests

- `cargo test`: 45 tests, all pass (15 unit, 13 API scenarios against an in-memory store,
  17 against a real mongo:3.4). Full output: [cargo-test.txt](cargo-test.txt).
  The MongoDB tests also cover reading the exact fixture documents from `api-spec/hooks.js`
  (including a dangling DBRef) and verify the written documents byte-layout/types.
- `cargo clippy --all-targets -- -D warnings`: clean, see [cargo-clippy.txt](cargo-clippy.txt).

## Wire compatibility (diff vs live Java service)

Tool: `scripts/compare_with_java.py`. Responses are compared after normalizing only
timestamps and newly generated ObjectIds.

| Scenario | Requests | Differences | Report |
|---|---|---|---|
| Read-only, both services reading the same seeded copy of the baseline production DB (also vs live baseline `http://carts`) | 58 | 0 | [diff-read-seeded-data.md](diff-read-seeded-data.md) |
| Identical mutating scenario (add/increment/PATCH/DELETE/merge/coercions/all error paths) against Java-ref and Rust, each on its own copy | 31 | 0 | [diff-write-scenario.md](diff-write-scenario.md) |
| Java service reading the database written by the Rust scenario above | 60 | 0 | [diff-java-reading-rust-written-db.md](diff-java-reading-rust-written-db.md) |
| Rust service reading the database written by the Java scenario above | 60 | 0 | [diff-rust-reading-java-written-db.md](diff-rust-reading-java-written-db.md) |

Seed data was produced by exercising the real baseline site (login as `user`/`password`
and `user1`/`password`, catalogue adds, cart update, anonymous session carts) and copied
out of `baseline-carts-db-1` with `mongodump`.

Known intentional deviations from the Java service:
- Error `message` texts for JSON parse failures come from serde_json, not Jackson
  (status, error, exception and path fields match).
- Dangling item references are skipped instead of rendered as JSON `null`
  (the `null` broke the real front-end/orders clients anyway).
- The Spring Data REST endpoints (`/items`, `/profile`, ...) are not reimplemented;
  no client uses them.

## Load test (oha 1.17, 30 s, 50 connections, same host, services run one at a time)

`GET /carts/{id}/items`:

| Service | req/s | avg | p50 | p90 | p99 | max |
|---|---|---|---|---|---|---|
| Rust | 10,581 | 4.7 ms | 4.4 ms | 7.3 ms | 12.1 ms | 67 ms |
| Java | 1,198 | 41.7 ms | 23.3 ms | 102.8 ms | 254.1 ms | 583 ms |

`POST /carts/{id}/items` (add/increment item):

| Service | req/s | avg | p50 | p90 | p99 | max |
|---|---|---|---|---|---|---|
| Rust | 4,545 | 11.0 ms | 10.7 ms | 16.6 ms | 22.8 ms | 53 ms |
| Java | 469 | 106.6 ms | 82.5 ms | 231.3 ms | 459.9 ms | 905 ms |

Full oha output: [loadtest/](loadtest).

## Resources

`docker stats --no-stream` after the load tests:

| Container | CPU | Memory |
|---|---|---|
| carts-rs-svc (Rust) | 0.00% | 6.98 MiB |
| carts-rs-javaref (Java, `-Xmx128m`) | 0.12% | 296.3 MiB |

Image size: `sockshop-rs/carts:dev` 121 MB vs `weaveworksdemos/carts:0.4.8` 299 MB.
