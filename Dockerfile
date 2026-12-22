# syntax=docker/dockerfile:1
# Multi-stage, multi-arch (amd64 + arm64) build for Ectovox.
# No embedding model is baked into the image; models download at runtime into /data/models.

# --- Stage 1: Build Vue 3 + Tailwind CSS v4 admin console ---
FROM node:22-slim AS web-builder
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run typecheck && npm run build

# --- Stage 2: Build Rust binary (with embedded web/dist) ---
FROM rust:1.99-slim-bookworm AS rust-builder
RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config cmake build-essential curl \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src/ ./src/
COPY --from=web-builder /src/web/dist ./web/dist
RUN cargo build --release --locked --no-default-features --features ort-bundled

# --- Stage 3: Minimal runtime ---
FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 ectovox \
    && mkdir -p /data/models \
    && chown -R ectovox:ectovox /data

COPY --from=rust-builder /src/target/release/ectovox /usr/local/bin/ectovox

ENV ECTOVOX_BIND=0.0.0.0:8000 \
    ECTOVOX_DATA_DIR=/data \
    HF_HOME=/data/models \
    RUST_LOG=ectovox=info,tower_http=info

VOLUME ["/data"]
USER ectovox
EXPOSE 8000

HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --retries=3 \
    CMD ["/bin/bash", "-c", "PORT=${ECTOVOX_BIND##*:}; exec 3<>/dev/tcp/127.0.0.1/${PORT:-8000} && printf 'GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n' >&3 && grep -q '200 OK' <&3"]

ENTRYPOINT ["/usr/local/bin/ectovox"]
