#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [ -z "${WAYLAND_DISPLAY:-}" ] && [ -z "${DISPLAY:-}" ]; then
  echo "Error: Neither WAYLAND_DISPLAY nor DISPLAY is set. Ensure a GUI display or WSLg is enabled." >&2
  exit 1
fi

if command -v watchexec >/dev/null 2>&1; then
  echo "[dev] Watching src/, assets/, Cargo.toml via watchexec (auto-rebuild & restart)..."
  exec watchexec \
    --restart \
    --stop-signal SIGTERM \
    --stop-timeout 5s \
    --watch src \
    --watch assets \
    --watch Cargo.toml \
    --watch Cargo.lock \
    -- cargo run "$@"
fi

echo "[dev] Tip: install 'watchexec' for event-driven reload; falling back to 1s polling loop."

APP_PID=""
APP_ARGS=("$@")

cleanup() {
  if [ -n "$APP_PID" ] && kill -0 "$APP_PID" 2>/dev/null; then
    kill -TERM "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT INT TERM

fingerprint() {
  find src assets Cargo.toml Cargo.lock -type f 2>/dev/null | sort | xargs sha256sum 2>/dev/null | sha256sum | awk '{print $1}'
}

build_and_run() {
  local t0 t1
  t0="$(date +%s)"
  echo "[dev] Building Linux debug binary..."
  if ! cargo build; then
    echo "[dev] Build failed; waiting for next change..."
    return 1
  fi
  t1="$(date +%s)"
  cleanup
  echo "[dev] Built in $((t1 - t0))s. Launching GUI..."
  ./target/debug/supergateway-tray "${APP_ARGS[@]}" &
  APP_PID=$!
}

LAST=""
while true; do
  CUR="$(fingerprint)"
  if [ "$CUR" != "$LAST" ]; then
    LAST="$CUR"
    build_and_run || true
  fi
  sleep 1
done
