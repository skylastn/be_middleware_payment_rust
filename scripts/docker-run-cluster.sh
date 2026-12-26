#!/usr/bin/env bash
set -euo pipefail

# ==============================================================================
# Dual Web + Queue Worker + Scheduler Cluster via Docker Run (Rust backend)
# Architecture:
#   - payment-rust-web-1     (127.0.0.1:2011 -> 8000, primary web replica)
#   - payment-rust-web-2     (127.0.0.1:2012 -> 8000, secondary web replica)
#   - payment-rust-worker    (Dedicated queue:work processor)
#   - payment-rust-scheduler (Single schedule:work runner)
#
# Notes:
#   - Schema migrations/seeders are owned by the Laravel PHP app, not Rust.
#   - Container names use the `payment-rust-` prefix so PHP and Rust clusters
#     can run side by side during cutover (override WEB1_PORT/WEB2_PORT if needed).
#
# Flags:
#   --build     Force local Docker BuildKit build before starting
#   --no-build  Never build locally; fail fast if image is missing (for CI)
# ==============================================================================

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$PROJECT_DIR"

BUILD_MODE="auto"
for arg in "$@"; do
    case "$arg" in
        --build)
            if [ "$BUILD_MODE" = "no-build" ]; then
                echo "ERROR: Cannot combine --build and --no-build." >&2
                exit 1
            fi
            BUILD_MODE="build"
            ;;
        --no-build)
            if [ "$BUILD_MODE" = "build" ]; then
                echo "ERROR: Cannot combine --build and --no-build." >&2
                exit 1
            fi
            BUILD_MODE="no-build"
            ;;
        *)
            echo "ERROR: Unknown argument '$arg'. Usage: $0 [--build|--no-build]" >&2
            exit 1
            ;;
    esac
done

# Preserve caller-supplied APP_DOCKER_IMAGE (e.g. immutable SHA tag from CI)
# so sourcing .env below cannot silently overwrite it with a moving tag.
PASSED_IMAGE_TAG="${APP_DOCKER_IMAGE:-}"

if [ -f .env ]; then
    set -a
    . ./.env
    set +a
else
    echo "ERROR: .env not found in $PROJECT_DIR." >&2
    exit 1
fi

IMAGE_TAG="${PASSED_IMAGE_TAG:-${APP_DOCKER_IMAGE:-middleware-payment-rust:${APP_ENV:-prod}}}"
CLUSTER_NET="${CLUSTER_NETWORK:-middleware-cluster-net}"
WEB1_PORT="${WEB1_PORT:-2011}"
WEB2_PORT="${WEB2_PORT:-2012}"
CLUSTER_MEMORY="${CLUSTER_MEMORY:-2g}"
CLUSTER_CPUS="${CLUSTER_CPUS:-2.0}"
WORKER_SLEEP="${WORKER_SLEEP:-3}"
WORKER_CONCURRENCY="${WORKER_CONCURRENCY:-1}"
HEALTH_TIMEOUT="${CLUSTER_HEALTH_TIMEOUT:-90}"

echo "========================================================"
echo " Starting Rust Backend 4-Container Cluster"
echo " Image:        $IMAGE_TAG"
echo " Build Mode:   $BUILD_MODE"
echo " Network:      $CLUSTER_NET"
echo " Limits:       ${CLUSTER_MEMORY} RAM / ${CLUSTER_CPUS} CPU per container"
echo " Web 1 Port:   127.0.0.1:$WEB1_PORT"
echo " Web 2 Port:   127.0.0.1:$WEB2_PORT"
echo " Worker:       payment-rust-worker (sleep=${WORKER_SLEEP}s, concurrency=${WORKER_CONCURRENCY})"
echo " Scheduler:    payment-rust-scheduler (schedule:work)"
echo "========================================================"

# 1. Ensure Docker Network exists
if ! docker network inspect "$CLUSTER_NET" >/dev/null 2>&1; then
    echo "Creating Docker network: $CLUSTER_NET..."
    docker network create "$CLUSTER_NET" >/dev/null
fi

# 2. Ensure host directories exist and are writable by container user `app` (uid 1000)
mkdir -p storage/logs storage/app/private storage/app/public/payment-methods
chmod -R 777 storage 2>/dev/null || true

# 3. Resolve image according to build mode
if [ "$BUILD_MODE" = "build" ]; then
    echo "Building Docker image: $IMAGE_TAG..."
    DOCKER_BUILDKIT=1 docker build -t "$IMAGE_TAG" .
elif [ "$BUILD_MODE" = "no-build" ]; then
    if ! docker image inspect "$IMAGE_TAG" >/dev/null 2>&1; then
        echo "ERROR: Docker image '$IMAGE_TAG' not found locally (--no-build set)." >&2
        exit 1
    fi
elif ! docker image inspect "$IMAGE_TAG" >/dev/null 2>&1; then
    echo "Image not found locally. Building Docker image: $IMAGE_TAG..."
    DOCKER_BUILDKIT=1 docker build -t "$IMAGE_TAG" .
fi

COMMON_FLAGS=(
    --restart unless-stopped
    --stop-timeout 15
    --memory "$CLUSTER_MEMORY"
    --cpus "$CLUSTER_CPUS"
    --log-driver json-file
    --log-opt max-size=20m
    --log-opt max-file=3
    --network "$CLUSTER_NET"
    --add-host=host.docker.internal:host-gateway
)

COMMON_MOUNTS=(
    -v "$PROJECT_DIR/.env:/var/www/app/.env:ro"
    -v "$PROJECT_DIR/storage/logs:/var/www/app/storage/logs"
    -v "$PROJECT_DIR/storage/app/private:/var/www/app/storage/app/private"
    -v "$PROJECT_DIR/storage/app/public:/var/www/app/storage/app/public"
)

COMMON_ENVS=(
    -e "APP_ENV=${APP_ENV:-prod}"
    -e "TZ=${TZ:-UTC}"
    -e "APP_TIMEZONE=${APP_TIMEZONE:-UTC}"
    -e "SERVER_HOST=0.0.0.0"
    -e "SERVER_PORT=8000"
    -e "DB_HOST=${DOCKER_DB_HOST:-${DB_HOST:-127.0.0.1}}"
    -e "REDIS_HOST=${DOCKER_REDIS_HOST:-${REDIS_HOST:-127.0.0.1}}"
    -e "RABBITMQ_HOST=${DOCKER_RABBITMQ_HOST:-${RABBITMQ_HOST:-localhost}}"
)

connect_network_if_needed() {
    local container="$1"
    local network="$2"

    [ -n "$network" ] || return 0
    [ "$network" != "$CLUSTER_NET" ] || return 0

    if ! docker network inspect "$network" >/dev/null 2>&1; then
        echo "ERROR: External Docker network '$network' does not exist." >&2
        exit 1
    fi

    if ! docker network inspect "$network" --format '{{range .Containers}}{{.Name}} {{end}}' \
        | tr ' ' '\n' | grep -qx "$container"; then
        echo "  Connecting $container to external network $network..."
        docker network connect "$network" "$container"
    fi
}

connect_external_networks() {
    local container="$1"
    local db_net="${DB_NETWORK:-}"
    local redis_net="${REDIS_NETWORK:-}"

    connect_network_if_needed "$container" "$db_net"
    if [ -n "$redis_net" ] && [ "$redis_net" != "$db_net" ]; then
        connect_network_if_needed "$container" "$redis_net"
    fi
}

replace_container() {
    local name="$1"
    shift

    if docker ps -a --format '{{.Names}}' | grep -qx "$name"; then
        echo "  Stopping existing $name..."
        docker stop -t 15 "$name" >/dev/null 2>&1 || true
        docker rm -f "$name" >/dev/null 2>&1 || true
    fi

    # Create first and attach external DB/Redis networks BEFORE starting so
    # the process can immediately resolve sibling DB/Redis containers.
    docker create --name "$name" "${COMMON_FLAGS[@]}" "${COMMON_MOUNTS[@]}" "${COMMON_ENVS[@]}" "$@" >/dev/null
    connect_external_networks "$name"
    docker start "$name" >/dev/null
}

wait_for_http_health() {
    local name="$1"
    local port="$2"
    local elapsed=0

    echo "  Waiting for $name health check (127.0.0.1:${port}/api/version, timeout ${HEALTH_TIMEOUT}s)..."
    while [ "$elapsed" -lt "$HEALTH_TIMEOUT" ]; do
        if [ "$(docker inspect -f '{{.State.Running}}' "$name" 2>/dev/null || echo false)" != "true" ]; then
            echo "ERROR: $name exited unexpectedly during startup." >&2
            docker logs --tail 80 "$name" >&2 || true
            exit 1
        fi

        if command -v curl >/dev/null 2>&1; then
            if curl -fsS --max-time 3 "http://127.0.0.1:${port}/api/version" >/dev/null 2>&1; then
                echo "  $name is healthy (${elapsed}s)."
                return 0
            fi
        elif docker exec "$name" curl -fsS --max-time 3 http://127.0.0.1:8000/api/version >/dev/null 2>&1; then
            echo "  $name is healthy (${elapsed}s)."
            return 0
        fi

        sleep 2
        elapsed=$((elapsed + 2))
    done

    echo "ERROR: $name did not become healthy within ${HEALTH_TIMEOUT}s." >&2
    docker logs --tail 80 "$name" >&2 || true
    exit 1
}

wait_for_running() {
    local name="$1"

    sleep 3
    if [ "$(docker inspect -f '{{.State.Running}}' "$name" 2>/dev/null || echo false)" != "true" ]; then
        echo "ERROR: $name is not running after startup." >&2
        docker logs --tail 80 "$name" >&2 || true
        exit 1
    fi
    echo "  $name is running."
}

# 4. Rolling update Container 1: Web 1 (Web 2 continues serving until Web 1 passes /api/version)
echo "Launching payment-rust-web-1 on 127.0.0.1:$WEB1_PORT..."
replace_container payment-rust-web-1 \
    -p "127.0.0.1:${WEB1_PORT}:8000" \
    "$IMAGE_TAG" \
    /usr/local/bin/middleware-payment serve --host=0.0.0.0 --port=8000
wait_for_http_health payment-rust-web-1 "$WEB1_PORT"

# 5. Rolling update Container 2: Web 2 (secondary replica)
echo "Launching payment-rust-web-2 on 127.0.0.1:$WEB2_PORT..."
replace_container payment-rust-web-2 \
    -p "127.0.0.1:${WEB2_PORT}:8000" \
    "$IMAGE_TAG" \
    /usr/local/bin/middleware-payment serve --host=0.0.0.0 --port=8000
wait_for_http_health payment-rust-web-2 "$WEB2_PORT"

# 6. Launch Container 3: Queue Worker (dedicated background processor)
# Retries come from each job's attributes, so the worker takes no --tries.
echo "Launching payment-rust-worker..."
replace_container payment-rust-worker \
    --no-healthcheck \
    "$IMAGE_TAG" \
    /usr/local/bin/middleware-payment queue:work --sleep="$WORKER_SLEEP" --concurrency="$WORKER_CONCURRENCY"
wait_for_running payment-rust-worker

# 7. Launch Container 4: Scheduler (single instance for scheduled tasks)
echo "Launching payment-rust-scheduler..."
replace_container payment-rust-scheduler \
    --no-healthcheck \
    "$IMAGE_TAG" \
    /usr/local/bin/middleware-payment schedule:work
wait_for_running payment-rust-scheduler

echo ""
echo "=== Rust Cluster Status ==="
docker ps --filter "name=payment-rust-" --format "table {{.Names}}\t{{.Status}}\t{{.Ports}}"
echo ""
echo "All 4 Rust containers are healthy/running!"
echo "Configure your Nginx host / aaPanel upstream using 'deploy/cluster-upstream.conf'."
