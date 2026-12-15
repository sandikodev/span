#!/usr/bin/env bash
# Hot-reload Windows builds from Linux into the span-win Docker VM.
#
# Usage:
#   ./scripts/dev-win-vm.sh            # watch src/, assets/, Cargo.* and rebuild on change
#   ./scripts/dev-win-vm.sh --once     # single build + stage + trigger VM reload
#   SPAN_DEV_RELEASE=1 ./scripts/dev-win-vm.sh --once
#
# Inside the span-win VM, run once in an interactive terminal:
#   powershell -ExecutionPolicy Bypass -File \\host.lan\Data\watch-dev.ps1
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
IMAGE="${SPAN_VERIFY_IMAGE:-span-verify:1.95}"
SHARED_DIR="${SPAN_VM_SHARED:-/home/dev/span-vm/windows/shared}"
XWIN_HOST_CACHE="${SPAN_XWIN_CACHE:-$HOME/.cache/span-xwin}"
CARGO_HOST_CACHE="${SPAN_CARGO_CACHE:-$HOME/.cache/span-cargo}"
PROFILE_DIR="debug"
BUILD_FLAGS="--target x86_64-pc-windows-msvc --xwin-arch x86_64 --bins"
if [[ "${SPAN_DEV_RELEASE:-0}" == "1" ]]; then
    PROFILE_DIR="release"
    BUILD_FLAGS="--release $BUILD_FLAGS"
fi

build_and_stage() {
    local t0 t1 bin_dir stamp
    mkdir -p "$SHARED_DIR" "$XWIN_HOST_CACHE" "$CARGO_HOST_CACHE/registry" "$CARGO_HOST_CACHE/git"
    t0="$(date +%s)"
    echo "[dev-win-vm] Building Windows ($PROFILE_DIR) via cargo-xwin..."
    if ! docker run --rm \
        --network host \
        --user "$(id -u):$(id -g)" \
        --env HOME=/tmp/span-home \
        --env XWIN_CACHE_DIR=/opt/xwin-cache \
        --volume "$ROOT:/work" \
        --volume "$XWIN_HOST_CACHE:/opt/xwin-cache" \
        --volume "$CARGO_HOST_CACHE/registry:/opt/cargo/registry" \
        --volume "$CARGO_HOST_CACHE/git:/opt/cargo/git" \
        --workdir /work \
        --entrypoint bash \
        "$IMAGE" -euo pipefail -c "mkdir -p /tmp/span-home; rustup target add x86_64-pc-windows-msvc >/dev/null 2>&1 || true; cargo xwin build $BUILD_FLAGS"; then
        echo "[dev-win-vm] Build failed; waiting for next change..." >&2
        return 1
    fi
    t1="$(date +%s)"

    bin_dir="$ROOT/target/x86_64-pc-windows-msvc/$PROFILE_DIR"
    cp "$bin_dir/span.exe" "$SHARED_DIR/.span.exe.tmp"
    cp "$bin_dir/span-gui.exe" "$SHARED_DIR/.span-gui.exe.tmp"
    mv "$SHARED_DIR/.span.exe.tmp" "$SHARED_DIR/span.exe"
    mv "$SHARED_DIR/.span-gui.exe.tmp" "$SHARED_DIR/span-gui.exe"

    stamp="$(date -Iseconds)"
    printf '%s\n' "$stamp" > "$SHARED_DIR/dev-stamp.txt"
    echo "[dev-win-vm] Built in $((t1 - t0))s -> staged to $SHARED_DIR (stamp: $stamp)"
}

if [[ "${1:-}" == "--once" ]]; then
    build_and_stage
    exit $?
fi

if command -v watchexec >/dev/null 2>&1; then
    echo "[dev-win-vm] Watching src/, assets/, Cargo.toml via watchexec..."
    exec watchexec \
        --watch "$ROOT/src" \
        --watch "$ROOT/assets" \
        --watch "$ROOT/Cargo.toml" \
        --watch "$ROOT/Cargo.lock" \
        -- "$0" --once
fi

echo "[dev-win-vm] Polling every 1s (install watchexec for event-driven reload)..."
fingerprint() {
    find "$ROOT/src" "$ROOT/assets" "$ROOT/Cargo.toml" "$ROOT/Cargo.lock" -type f 2>/dev/null \
        | sort | xargs sha256sum 2>/dev/null | sha256sum | awk '{print $1}'
}

LAST=""
while true; do
    CUR="$(fingerprint)"
    if [[ "$CUR" != "$LAST" ]]; then
        LAST="$CUR"
        build_and_stage || true
    fi
    sleep 1
done
