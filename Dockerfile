# syntax=docker/dockerfile:1
#
# Sock Shop carts service (Rust).
#
#   docker build -t weaveworksdemos/carts .
#
# Behind a TLS-intercepting proxy, pass the proxy as a build arg and its CA
# bundle as an (optional) build secret; neither ends up in the image:
#
#   docker build --network host \
#     --build-arg HTTPS_PROXY=http://proxy:3128 --build-arg HTTP_PROXY=http://proxy:3128 \
#     --secret id=ca,src=/path/to/ca-bundle.crt -t weaveworksdemos/carts .

ARG RUST_VERSION=1.97

FROM rust:${RUST_VERSION}-slim-bookworm AS builder
WORKDIR /src

# Fetch and build dependencies first so they are cached independently of
# the application sources.
COPY Cargo.toml Cargo.lock ./
RUN --mount=type=secret,id=ca,required=false \
    if [ -s /run/secrets/ca ]; then \
      export CARGO_HTTP_CAINFO=/run/secrets/ca SSL_CERT_FILE=/run/secrets/ca; \
    fi; \
    mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
    && cargo fetch --locked \
    && cargo build --release --frozen \
    && rm -rf src

COPY src ./src
RUN touch src/main.rs src/lib.rs && cargo build --release --frozen \
    && cp target/release/carts /usr/local/bin/carts

# Tiny helper that grants a file cap_net_bind_service=+ep (like `setcap`)
# without needing libcap/apt.
COPY docker/set-net-bind-cap.rs ./
RUN rustc -O -o /usr/local/bin/set-net-bind-cap set-net-bind-cap.rs

FROM debian:bookworm-slim

ARG BUILD_DATE
ARG BUILD_VERSION
ARG COMMIT

ENV SERVICE_USER=myuser \
    SERVICE_UID=10001 \
    SERVICE_GROUP=mygroup \
    SERVICE_GID=10001

COPY --from=builder /usr/local/bin/carts /usr/local/bin/carts
COPY --from=builder /usr/local/bin/set-net-bind-cap /tmp/set-net-bind-cap

# Run as an unprivileged user that may still bind port 80: deployments drop
# all capabilities except NET_BIND_SERVICE (the Java image did the same with
# `setcap` on `java`).
RUN /tmp/set-net-bind-cap /usr/local/bin/carts \
    && rm /tmp/set-net-bind-cap \
    && groupadd --gid ${SERVICE_GID} ${SERVICE_GROUP} \
    && useradd --uid ${SERVICE_UID} --gid ${SERVICE_GID} --no-create-home \
       --shell /usr/sbin/nologin ${SERVICE_USER}

USER 10001:10001

ENV PORT=80 \
    MONGO_HOST=carts-db \
    MONGO_DB=data \
    RUST_LOG=info

EXPOSE 80

LABEL org.label-schema.vendor="Weaveworks" \
  org.label-schema.build-date="${BUILD_DATE}" \
  org.label-schema.version="${BUILD_VERSION}" \
  org.label-schema.name="Socks Shop: Cart" \
  org.label-schema.description="REST API for Cart service" \
  org.label-schema.url="https://github.com/microservices-demo/carts" \
  org.label-schema.vcs-url="github.com:microservices-demo/carts.git" \
  org.label-schema.vcs-ref="${COMMIT}" \
  org.label-schema.schema-version="1.0"

ENTRYPOINT ["/usr/local/bin/carts"]
