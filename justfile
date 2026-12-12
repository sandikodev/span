set shell := ["bash", "-euo", "pipefail", "-c"]

# List available developer recipes
default:
    @just --list

# Run the desktop app once
run *args:
    cargo run -- {{ args }}

# Live-reload Linux/macOS/WSLg GUI (uses watchexec when available)
dev:
    ./scripts/dev-linux-wslg.sh

# Live-reload Windows binary from WSL via cargo-xwin
dev-win:
    ./scripts/dev-win-from-wsl.sh

# Format all Rust sources
fmt:
    cargo fmt --all

# Check formatting and clippy lints strictly
lint:
    cargo fmt --all -- --check
    cargo clippy --all-targets -- -D warnings

# Run the offline unit and integration test suite
test:
    cargo test

# Full verification (format, clippy, tests, and Windows cross-clippy if cargo-xwin is installed)
check: lint test
    @if command -v cargo-xwin >/dev/null 2>&1; then cargo xwin clippy --all-targets --target x86_64-pc-windows-msvc -- -D warnings; fi

# Build portable Linux + Windows release binaries in dist/
release:
    ./scripts/build-release.sh
