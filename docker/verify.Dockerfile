# syntax=docker/dockerfile:1
#
# Span verification toolchain.
#
# The development VPS has no C compiler, no X11/Wayland development headers and
# no display server, so every Span build, lint and test runs inside this image.
# It mirrors the GitHub Actions Linux job and adds what the host lacks:
#
#   * build-essential + clang/lld (linking, LLVM tools for cross targets)
#   * GUI development headers required by cpui (xkbcommon, wayland, dbus)
#   * Xvfb + x11vnc + openbox (headless GUI smoke tests)
#   * bun + supergateway and cloudflared (the real stack Span supervises)
#   * cargo-xwin (Windows MSVC cross-check/cross-build from Linux)
#
# Build with scripts/verify.sh; do not run ad-hoc.

ARG RUST_VERSION=1.95
FROM rust:${RUST_VERSION}-bookworm

SHELL ["/bin/bash", "-euo", "pipefail", "-c"]

ENV DEBIAN_FRONTEND=noninteractive \
    CARGO_HOME=/opt/cargo \
    RUSTUP_HOME=/usr/local/rustup \
    BUN_INSTALL=/usr/local \
    XWIN_CACHE_DIR=/opt/xwin-cache \
    CARGO_TERM_COLOR=always

RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential pkg-config ca-certificates curl git jq \
        unzip xz-utils file zip dpkg-dev \
        clang lld llvm \
        wixl wixl-data \
        libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libdbus-1-dev \
        libx11-6 libx11-dev libxext6 libxrender1 \
        xvfb x11-utils x11vnc openbox \
        fonts-dejavu-core imagemagick \
    && rm -rf /var/lib/apt/lists/*

RUN rustup component add rustfmt clippy

# Node.js: supergateway's launcher is a `#!/usr/bin/env node` script, so a real
# node runtime is required even though Span prefers bun when both are present.
ARG NODE_VERSION=22.13.0
RUN curl -4 -fsSL --retry 3 --retry-delay 2 --no-progress-meter \
        -o /tmp/node.tar.xz \
        "https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-linux-x64.tar.xz" \
    && tar -xJf /tmp/node.tar.xz -C /usr/local --strip-components=1 \
    && rm -f /tmp/node.tar.xz \
    && node --version \
    && npm --version

# bun + supergateway: the MCP gateway Span supervises.
RUN curl -fsSL https://bun.sh/install | bash \
    && bun --version \
    && (bun install -g supergateway || true) \
    && (supergateway --help >/dev/null 2>&1 || true)

# cloudflared: the quick-tunnel provider.
# The raw binary is used instead of the .deb: the package's post-install script
# waits for service management that does not exist inside a build container.
RUN curl -4 -fsSL --retry 3 --retry-delay 2 --no-progress-meter \
        -o /tmp/cloudflared \
        https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64 \
    && install -m 0755 /tmp/cloudflared /usr/local/bin/cloudflared \
    && rm -f /tmp/cloudflared \
    && cloudflared --version

# cargo-xwin: Windows (MSVC) cross-check and cross-build from Linux.
RUN curl -4 -fsSL --retry 3 --retry-delay 2 --no-progress-meter \
        -o /tmp/cargo-xwin.tar.gz \
        https://github.com/rust-cross/cargo-xwin/releases/download/v0.25.0/cargo-xwin-v0.25.0.x86_64-unknown-linux-musl.tar.gz \
    && tar -xzf /tmp/cargo-xwin.tar.gz -C /usr/local/bin cargo-xwin \
    && rm -f /tmp/cargo-xwin.tar.gz \
    && cargo-xwin --version

# cargo-deb: builds the Linux .deb from [package.metadata.deb].
RUN curl -4 -fsSL --retry 3 --retry-delay 2 --no-progress-meter \
        -o /tmp/cargo-deb.deb \
        https://github.com/kornelski/cargo-deb/releases/download/v3.8.0/cargo-deb_3.8.0-1_amd64.deb \
    && dpkg -i /tmp/cargo-deb.deb \
    && rm -f /tmp/cargo-deb.deb \
    && cargo-deb --version

# The container runs as the invoking host uid/gid so artifacts stay owned by the
# operator. The cargo registry and the xwin cache must therefore be writable by
# any uid; the rustup toolchain itself stays read-only.
RUN cp -a /usr/local/cargo /opt/cargo \
    && chmod -R a+rwX /opt/cargo \
    && mkdir -p /opt/xwin-cache \
    && chmod -R a+rwX /opt/xwin-cache

WORKDIR /work
