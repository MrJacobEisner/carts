# syntax=docker/dockerfile:1

FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
# Build dependencies first so they are cached independently of the service sources.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
    && cargo build --release --locked && rm -rf src
COPY src ./src
RUN touch src/main.rs src/lib.rs && cargo build --release --locked \
    && strip target/release/carts

FROM alpine:3.20
ARG BUILD_DATE
ARG BUILD_VERSION
ARG COMMIT
ENV SERVICE_USER=myuser SERVICE_UID=10001 SERVICE_GROUP=mygroup SERVICE_GID=10001
RUN addgroup -g ${SERVICE_GID} -S ${SERVICE_GROUP} \
    && adduser -u ${SERVICE_UID} -S -G ${SERVICE_GROUP} -H -s /sbin/nologin ${SERVICE_USER}
COPY --from=build /src/target/release/carts /usr/local/bin/carts
# Allow the non-root user to bind port 80 (compose/k8s keep only NET_BIND_SERVICE).
RUN apk add --no-cache libcap \
    && setcap cap_net_bind_service=+ep /usr/local/bin/carts \
    && apk del libcap
WORKDIR /usr/src/app
USER ${SERVICE_USER}
EXPOSE 80
LABEL org.label-schema.vendor="Weaveworks" \
  org.label-schema.build-date="${BUILD_DATE}" \
  org.label-schema.version="${BUILD_VERSION}" \
  org.label-schema.name="Socks Shop: Cart" \
  org.label-schema.description="REST API for Cart service (Rust)" \
  org.label-schema.url="https://github.com/MrJacobEisner/carts" \
  org.label-schema.vcs-url="github.com:MrJacobEisner/carts.git" \
  org.label-schema.vcs-ref="${COMMIT}" \
  org.label-schema.schema-version="1.0"
ENTRYPOINT ["/usr/local/bin/carts", "--port=80"]
