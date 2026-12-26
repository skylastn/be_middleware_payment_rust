# ============================================
# Stage 1: build the Admin React (Vite + React)
# ============================================
FROM oven/bun:1-alpine AS frontend-builder
RUN apk add --no-cache nodejs

WORKDIR /app

COPY package.json bun.lock* tsconfig*.json ./
RUN bun install --frozen-lockfile

COPY resources/js ./resources/js
COPY resources/css ./resources/css
COPY vite.config.js ./
RUN mkdir -p public && bun run build

# ============================================
# Stage 2: build the Rust binary
# ============================================
FROM rust:1.99-bookworm AS builder

WORKDIR /app

# `openssl` comes from the system for the RSA helpers, as in local builds.
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config libssl-dev \
    && rm -rf /var/lib/apt/lists/*

# Cache the dependency build: copy the manifests first.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && printf 'fn main() {}\n' > src/main.rs && printf '' > src/lib.rs \
    && cargo build --release \
    && rm -rf src

COPY src ./src
RUN touch src/main.rs src/lib.rs && cargo build --release

# ============================================
# Stage 3: runtime
# ============================================
FROM debian:bookworm-slim

WORKDIR /var/www/app

# TLS roots for outbound HTTPS calls, and timezone data for the SNAP
# timestamps (Asia/Jakarta, UTC).
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata supervisor curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 1000 app

COPY --from=builder /app/target/release/middleware-payment /usr/local/bin/middleware-payment
# The backoffice shell serves Vite's built assets from here.
COPY --from=frontend-builder /app/public/build ./public/build
COPY deploy/supervisor-docker.conf /etc/supervisor/supervisord.conf
RUN chmod 0644 /etc/supervisor/supervisord.conf

ENV APP_ENV=production \
    SERVER_HOST=0.0.0.0 \
    SERVER_PORT=8000

EXPOSE 8000

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS "http://127.0.0.1:${SERVER_PORT}/api/version" || exit 1

USER app

# The web server, the queue workers, and the scheduler.
CMD ["supervisord", "-n", "-c", "/etc/supervisor/supervisord.conf"]
