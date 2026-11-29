FROM rust:1-bookworm AS build
WORKDIR /src
# Optional, e.g. --build-arg CARGO_BUILD_JOBS=2 on small machines.
ARG CARGO_BUILD_JOBS

# Build dependencies in their own layer so source changes do not rebuild them.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src \
    && echo 'fn main() {}' > src/main.rs \
    && touch src/lib.rs \
    && cargo build --release --locked \
    && rm -rf src

COPY src ./src
RUN touch src/main.rs src/lib.rs \
    && cargo build --release --locked \
    && cp target/release/carts /usr/local/bin/carts

FROM debian:bookworm-slim

ARG BUILD_DATE
ARG BUILD_VERSION
ARG COMMIT

# setcap lets the non-root user bind :80 under `cap_drop: all` + `cap_add: NET_BIND_SERVICE`.
COPY --from=build /usr/local/bin/carts /usr/local/bin/carts
RUN apt-get update \
    && apt-get install -y --no-install-recommends libcap2-bin \
    && setcap cap_net_bind_service=+ep /usr/local/bin/carts \
    && apt-get purge -y --auto-remove libcap2-bin \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 carts \
    && useradd --system --uid 10001 --gid carts --no-create-home --shell /usr/sbin/nologin carts

LABEL org.opencontainers.image.title="Sock Shop: Carts" \
      org.opencontainers.image.description="REST API for the Sock Shop carts service (Rust)" \
      org.opencontainers.image.source="https://github.com/microservices-demo/carts" \
      org.opencontainers.image.created="${BUILD_DATE}" \
      org.opencontainers.image.version="${BUILD_VERSION}" \
      org.opencontainers.image.revision="${COMMIT}"

USER 10001:10001
ENV PORT=80
EXPOSE 80
ENTRYPOINT ["/usr/local/bin/carts"]
