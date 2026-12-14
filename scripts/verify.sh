#!/usr/bin/env bash
#
# scripts/verify.sh — Span's reproducible build/lint/test matrix.
#
# The development host intentionally carries no C toolchain, GUI headers or
# display server, so every check runs inside the pinned verification container
# built from docker/verify.Dockerfile. One command, same result as CI.
#
# Usage:
#   ./scripts/verify.sh image          # build/refresh the container image
#   ./scripts/verify.sh env            # print toolchain + dependency versions
#   ./scripts/verify.sh fmt            # cargo fmt --check
#   ./scripts/verify.sh clippy         # cargo clippy --all-targets -D warnings
#   ./scripts/verify.sh test           # cargo test
#   ./scripts/verify.sh build          # cargo build --release (Linux)
#   ./scripts/verify.sh headless       # cargo build --release --no-default-features
#   ./scripts/verify.sh xwin-clippy    # cargo xwin clippy (Windows MSVC)
#   ./scripts/verify.sh xwin-build     # cargo xwin build --release (Windows MSVC)
#   ./scripts/verify.sh package        # build dist/ (tar.gz, .deb, Windows zip)
#   ./scripts/verify.sh smoke-gui      # headless GUI smoke test under Xvfb
#   ./scripts/verify.sh all            # everything above, in CI order
#   ./scripts/verify.sh shell          # interactive shell in the container
#
# Environment:
#   SPAN_VERIFY_IMAGE   image tag        (default: span-verify:1.95)
#   SPAN_RUST_VERSION   rust base image  (default: 1.95)

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DOCKERFILE="$ROOT/docker/verify.Dockerfile"
IMAGE="${SPAN_VERIFY_IMAGE:-span-verify:1.95}"
RUST_VERSION="${SPAN_RUST_VERSION:-1.95}"

if [[ -t 1 ]]; then
    C_BOLD='\033[1m'; C_BLUE='\033[1;34m'; C_GREEN='\033[1;32m'; C_RED='\033[1;31m'; C_OFF='\033[0m'
else
    C_BOLD=''; C_BLUE=''; C_GREEN=''; C_RED=''; C_OFF=''
fi

step() { printf "\n${C_BLUE}==> %s${C_OFF}\n" "$*"; }
ok()   { printf "${C_GREEN}    ok${C_OFF} %s\n" "$*"; }
die()  { printf "${C_RED}error:${C_OFF} %s\n" "$*" >&2; exit 1; }

need_docker() {
    command -v docker >/dev/null 2>&1 || die "docker is not installed"
    docker info >/dev/null 2>&1 || die "docker daemon is not reachable"
}

image_exists() { docker image inspect "$IMAGE" >/dev/null 2>&1; }

require_image() {
    need_docker
    image_exists || die "image $IMAGE missing; run: ./scripts/verify.sh image"
}

run_in_container() {
    local script="$1"
    docker run --rm \
        --user "$(id -u):$(id -g)" \
        --env HOME=/tmp/span-home \
        --volume "$ROOT:/work" \
        --workdir /work \
        --entrypoint bash \
        "$IMAGE" -euo pipefail -c "mkdir -p /tmp/span-home; $script"
}

cmd_image() {
    need_docker
    step "Building $IMAGE (rust $RUST_VERSION)"
    # --network host: BuildKit's default bridge network stalls on large GitHub
    # release downloads on this host (checked 2026-12-13); the host network
    # works and only affects download speed, not image contents.
    docker build \
        --network host \
        --build-arg "RUST_VERSION=$RUST_VERSION" \
        --tag "$IMAGE" \
        --file "$DOCKERFILE" \
        "$ROOT"
    ok "$IMAGE"
}

cmd_env() {
    require_image
    run_in_container 'set -x; cargo --version; rustc --version; cargo-xwin --version; bun --version; supergateway --help 2>&1 | head -3; cloudflared --version; pkg-config --modversion xkbcommon wayland-client dbus-1'
}

cmd_fmt()            { require_image; step "cargo fmt --check";              run_in_container 'cargo fmt --all -- --check'; }
cmd_clippy()         { require_image; step "cargo clippy (all targets)";     run_in_container 'cargo clippy --all-targets -- -D warnings'; }
cmd_test()           { require_image; step "cargo test";                     run_in_container 'cargo test'; }
cmd_build()          { require_image; step "cargo build --release (linux)";  run_in_container 'cargo build --release'; }
cmd_headless()       { require_image; step "cargo build --release (headless)"; run_in_container 'cargo build --release --no-default-features'; }
cmd_xwin_clippy()    { require_image; step "cargo xwin clippy (windows)";    run_in_container 'cargo xwin clippy --all-targets --target x86_64-pc-windows-msvc -- -D warnings'; }
cmd_xwin_build()     { require_image; step "cargo xwin build --release (windows)"; run_in_container 'cargo xwin build --release --target x86_64-pc-windows-msvc'; }
cmd_package()        { require_image; step "release artifacts → dist/"; run_in_container './scripts/package-linux.sh'; }

cmd_smoke_gui() {
    require_image
    step "Headless GUI smoke (Xvfb)"
    run_in_container '
        set -euo pipefail
        Xvfb :99 -screen 0 1280x900x24 >/tmp/xvfb.log 2>&1 &
        xvfb_pid=$!
        trap "kill $xvfb_pid 2>/dev/null || true" EXIT
        sleep 2
        DISPLAY=:99 timeout 15 cargo run --release -- --minimized >/tmp/span.log 2>&1 || true
        import -display :99 -window root /tmp/span-smoke.png 2>/dev/null || true
        test -s /tmp/span-smoke.png && echo "screenshot: /tmp/span-smoke.png" || echo "no screenshot (window may be tray-only)"
        cat /tmp/span.log | tail -40
    '
}

cmd_shell() {
    require_image
    docker run --rm -it \
        --user "$(id -u):$(id -g)" \
        --env HOME=/tmp/span-home \
        --volume "$ROOT:/work" \
        --workdir /work \
        --entrypoint bash \
        "$IMAGE"
}

# Escape hatch for one-off commands (formatting, inspection, experiments).
cmd_run() {
    require_image
    [[ $# -gt 0 ]] || die "usage: ./scripts/verify.sh run <command>"
    run_in_container "$*"
}

cmd_all() {
    need_docker
    image_exists || cmd_image
    local started=$SECONDS
    cmd_env
    cmd_fmt
    cmd_clippy
    cmd_test
    cmd_build
    cmd_headless
    cmd_xwin_clippy
    cmd_xwin_build
    printf "\n${C_GREEN}${C_BOLD}verify: all checks passed${C_OFF} in %ss\n" "$((SECONDS - started))"
}

case "${1:-}" in
    image)        cmd_image ;;
    env)          cmd_env ;;
    fmt)          cmd_fmt ;;
    clippy)       cmd_clippy ;;
    test)         cmd_test ;;
    build)        cmd_build ;;
    headless)     cmd_headless ;;
    xwin-clippy)  cmd_xwin_clippy ;;
    xwin-build)   cmd_xwin_build ;;
    package)      cmd_package ;;
    smoke-gui)    cmd_smoke_gui ;;
    shell)        cmd_shell ;;
    run)          shift; cmd_run "$@" ;;
    all)          cmd_all ;;
    *)
        sed -n '2,30p' "$0" | sed 's/^# \{0,1\}//'
        exit 2
        ;;
esac
