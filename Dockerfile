# syntax=docker/dockerfile:1
# Build: docker build -t weaveworksdemos/carts .
FROM rust:1-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends libcap2-bin && rm -rf /var/lib/apt/lists/*
WORKDIR /src
# Cache dependencies separately from the application sources.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
    && cargo build --release --locked -j2 \
    && rm -rf src
COPY src ./src
RUN touch src/main.rs src/lib.rs \
    && cargo build --release --locked -j2 \
    && cp target/release/carts /carts \
    && setcap cap_net_bind_service=+ep /carts

FROM debian:bookworm-slim
RUN groupadd -r -g 10001 myuser && useradd -r -u 10001 -g myuser -s /usr/sbin/nologin myuser
# The binary carries cap_net_bind_service (set in the build stage) so the
# unprivileged user can bind port 80 with cap_drop: all + cap_add: NET_BIND_SERVICE.
COPY --from=build /carts /usr/local/bin/carts
USER myuser
EXPOSE 80

ARG BUILD_DATE
ARG BUILD_VERSION
ARG COMMIT
LABEL org.label-schema.vendor="Weaveworks" \
  org.label-schema.build-date="${BUILD_DATE}" \
  org.label-schema.version="${BUILD_VERSION}" \
  org.label-schema.name="Socks Shop: Cart" \
  org.label-schema.description="REST API for Cart service (Rust)" \
  org.label-schema.url="https://github.com/microservices-demo/carts" \
  org.label-schema.vcs-url="github.com:microservices-demo/carts.git" \
  org.label-schema.vcs-ref="${COMMIT}" \
  org.label-schema.schema-version="1.0"

# Listens on port 80 by default; override with PORT=N or "--port=N".
ENTRYPOINT ["/usr/local/bin/carts"]
