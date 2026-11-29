FROM rust:1.91-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY rust ./rust
RUN cargo build --locked --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /build/target/release/carts /usr/local/bin/carts
ENV PORT=80
EXPOSE 80
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/carts"]
