# syntax=docker/dockerfile:1.7

FROM lukemathwalker/cargo-chef:latest-rust-1 AS chef
WORKDIR /app

FROM chef AS planner
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --recipe-path recipe.json

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY migrations ./migrations
RUN cargo build --release --bin backend-server

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates curl \
  && rm -rf /var/lib/apt/lists/* \
  && groupadd --system --gid 10001 vergil \
  && useradd --system --uid 10001 --gid vergil --no-create-home vergil

WORKDIR /app
COPY --from=builder /app/target/release/backend-server /usr/local/bin/backend-server
COPY migrations /app/migrations

USER vergil
ENV SERVER_HOST=0.0.0.0
ENV SERVER_PORT=8080
ENV LOG_FORMAT=json
EXPOSE 8080

HEALTHCHECK --interval=15s --timeout=3s --start-period=10s --retries=3 \
  CMD curl -fsS http://127.0.0.1:8080/api/v1/health/live || exit 1

ENTRYPOINT ["/usr/local/bin/backend-server"]
