# Multi-stage build: compile on Debian, ship a small runtime image.
FROM rust:1-bookworm AS builder

WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev \
    && rm -rf /var/lib/apt/lists/*

# Cache dependency builds with a stub crate matching Cargo.lock
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && echo '' > src/lib.rs \
    && cargo build --locked --release \
    && rm -rf src

COPY src ./src
RUN touch src/main.rs src/lib.rs \
    && cargo build --locked --release \
    && strip target/release/carts

FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --uid 10001 carts

WORKDIR /app
COPY --from=builder /app/target/release/carts /app/carts

USER carts
EXPOSE 80

# Compatible with existing Compose: hostname carts, depends on carts-db, port 80
ENTRYPOINT ["/app/carts", "--port=80"]
