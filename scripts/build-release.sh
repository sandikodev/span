#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

mkdir -p dist

echo "[release] Running test suite..."
cargo test

echo "[release] Building Linux portable binary (x86_64-unknown-linux-gnu)..."
cargo build --release --target x86_64-unknown-linux-gnu
cp target/x86_64-unknown-linux-gnu/release/span dist/span-linux-x86_64

echo "[release] Building Windows portable binary (x86_64-pc-windows-msvc via cargo-xwin)..."
RUSTFLAGS="-C target-feature=+crt-static" cargo xwin build --release --target x86_64-pc-windows-msvc
cp target/x86_64-pc-windows-msvc/release/span.exe dist/span-windows-x86_64.exe

echo "[release] Artifacts ready:"
ls -lh dist/
sha256sum dist/*
