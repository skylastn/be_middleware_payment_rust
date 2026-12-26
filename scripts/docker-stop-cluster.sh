#!/usr/bin/env bash
set -e

echo "Stopping Rust backend cluster containers..."
for c in payment-rust-web-1 payment-rust-web-2 payment-rust-worker payment-rust-scheduler; do
    if docker ps -a --format '{{.Names}}' | grep -qx "$c"; then
        echo "  Stopping $c..."
        docker stop -t 15 "$c" >/dev/null 2>&1 || true
        docker rm -f "$c" >/dev/null 2>&1 || true
    fi
done

echo "Rust cluster containers stopped."
