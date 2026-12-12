#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

mkdir -p dist

echo "[release] Running test suite..."
cargo test

echo "[release] Building Linux portable binary (x86_64-unknown-linux-gnu)..."
cargo build --release --target x86_64-unknown-linux-gnu
cp target/x86_64-unknown-linux-gnu/release/supergateway-tray dist/supergateway-tray-linux-x86_64

echo "[release] Building Windows portable binary (x86_64-pc-windows-msvc via cargo-xwin)..."
cargo xwin build --release --target x86_64-pc-windows-msvc
cp target/x86_64-pc-windows-msvc/release/supergateway-tray.exe dist/supergateway-tray-windows-x86_64.exe

echo "[release] Artifacts ready:"
ls -lh dist/
sha256sum dist/*
