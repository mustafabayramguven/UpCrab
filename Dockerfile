# syntax=docker/dockerfile:1

FROM rust:1-alpine AS builder
WORKDIR /app

RUN apk add --no-cache musl-dev gcc pkgconfig

# Dependency caching layer
COPY Cargo.toml ./
RUN mkdir -p src web \
    && echo "fn main() {}" > src/main.rs \
    && touch web/.keep \
    && cargo build --release \
    && rm -rf src web

# Real build with embedded web assets
COPY src ./src
COPY web ./web
RUN touch src/main.rs && cargo build --release

FROM alpine:3.21 AS runtime
RUN apk add --no-cache ca-certificates tzdata libgcc \
    && addgroup -g 10001 -S appuser \
    && adduser -u 10001 -S -G appuser appuser \
    && mkdir -p /data \
    && chown -R appuser:appuser /data

COPY --from=builder /app/target/release/sosyalpulse /usr/local/bin/sosyalpulse

ENV BIND_ADDR=0.0.0.0:8080 \
    DATABASE_PATH=/data/sosyalpulse.db \
    TOKIO_WORKER_THREADS=2 \
    RUST_LOG=sosyalpulse=info,tower_http=warn

EXPOSE 8080
VOLUME ["/data"]

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD wget -qO- http://127.0.0.1:8080/api/v1/health >/dev/null 2>&1 || exit 1

USER appuser
ENTRYPOINT ["/usr/local/bin/sosyalpulse"]
