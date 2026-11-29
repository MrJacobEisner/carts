# carts: Java → Rust migration evidence

Reference implementation: `weaveworksdemos/carts:0.4.8` (the image the stack
ran; the Java source build does not start). Both were tested against the same
`mongo:4.4` database.

## Compatibility

| Check | Result | Raw output |
|---|---|---|
| The same 29-request sequence (all routes, error cases, merge, 405/404/415/400/500, trailing slash, HAL root) sent to Java and Rust, with ids/timestamps masked | Identical status codes, content types and bodies. The only difference is that the `allow` header is sent in a different position on 405. | [compat.sh](compat.sh), [compat-java.txt](compat-java.txt), [compat-rust.txt](compat-rust.txt), [compat-diff.txt](compat-diff.txt) |
| Java writes and Rust reads/patches/deletes, then the reverse, using the same DB | Same JSON from both readers. Each service can PATCH and DELETE items the other one wrote. Cart docs keep `_class` and `DBRef("item", …)`, and string ids stay strings. | [cross-read.txt](cross-read.txt) |
| Java service against mongo:4.4 | Works (all of the above ran against mongo:4.4) | |

## Tests (`cargo test`, MongoDB tests enabled)

The 14 unit tests, 11 route tests (in-memory store) and 2 MongoDB integration tests all pass. `cargo clippy --all-targets -D warnings` and `cargo fmt --check` are clean. See [cargo-test.txt](cargo-test.txt).

## Load test

[loadtest.sh](loadtest.sh) uses apache bench with concurrency 25 for 30 s per path, after a 10 s warm-up. Each container is limited to 1 CPU and 512 MB and runs with the compose security flags. Each run starts from a freshly dropped mongo:4.4. The data is real: customer ids from the user service and catalogue items with their prices.

| Metric | Java 0.4.8 | Rust | Rust vs Java |
|---|---|---|---|
| READ `GET /carts/{id}/items` req/s | 550 | 6,236 | 11.3× faster |
| READ latency p50 / p95 / p99 (ms) | 24 / 94 / 112 | 4 / 7 / 9 | |
| WRITE `POST /carts/{id}/items` req/s | 228 | 4,697 | 20.6× faster |
| WRITE latency p50 / p95 / p99 (ms) | 102 / 189 / 220 | 5 / 9 / 12 | |
| Errors (non-2xx, connect, receive, exceptions) | 0 | 0 | |
| Memory idle (after warm-up) | 319 MiB | 3.1 MiB | about 100× less |
| Memory under load (read / write) | 325 / 334 MiB | 3.9 / 3.9 MiB | |
| Image size | 301MB | 129 MB (debian-slim base 116 MB + 11 MB binary) | |

ab reports "Failed (Length)" on the WRITE runs. These are not errors: the quantity in the response body grows with each request, so the response length changes. Raw output is in [loadtest-java.txt](loadtest-java.txt) and [loadtest-rust.txt](loadtest-rust.txt).

When many clients add the same item to one cart at the same time, the final quantity is lower than the number of requests. Both implementations behave this way, because the Java service updates the quantity by reading it and then writing it back, with no lock in between, and the Rust service keeps that semantics.

## Known deliberate differences

- `/metrics`: Rust exposes `request_duration_seconds{service,method,route,status_code}` with the same buckets, plus the standard `process_*` metrics. The JVM metrics and Spring Boot actuator metrics (`jvm_*`, `counter_status_*`, `gauge_response_*`, `heap*`) are gone. Route labels are the real templates (`/carts/{customerId}/items`); the Java image reported Spring's generic `/{repository}/{id}/{property}`.
- Spring Data REST `/items`: Rust only provides the read-only views (`GET /`, `/items`, `/items/{id}`). Nothing in the stack used the write side of that export (POST/PUT/PATCH/DELETE on `/items`) or `/profile`.
- Error `message` text for malformed JSON is close to Jackson's wording but not byte-identical. The status code and `exception` fields match.
- The cart updates are atomic: items are added with `$push` and removed by setting the item list with `$set`. Java replaced the whole cart document. The documents end up with the same layout.
