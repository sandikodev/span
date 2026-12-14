#!/usr/bin/env bash
#
# scripts/package-linux.sh — build the Linux release artifacts into dist/.
#
# Produces:
#   dist/span-<version>-linux-x86_64.tar.gz   portable CLI + GUI binaries
#                                             + bundled pinned runtimes (./runtimes/)
#   dist/span_<version>-1_amd64.deb           Debian/Ubuntu package (cargo-deb;
#                                             binaries only — system components expected)
#   dist/SHA256SUMS
#
# Cross-builds the Windows executables and archives them too when cargo-xwin is
# available (the verification container has it):
#   dist/span-<version>-windows-x86_64.zip
#
# The MSI is built on Windows (cargo-wix in CI, portable WiX in the verification
# VM); see docs/RELEASE.md. It is deliberately not built here because wixl does
# not support the Environment table the real installer needs.
#
# Run it through the pinned container:
#   ./scripts/verify.sh package

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

need() {
    command -v "$1" >/dev/null 2>&1 || {
        echo "error: $1 is required to package Span" >&2
        exit 1
    }
}

need cargo
need jq
need tar
need sha256sum

VERSION="$(cargo metadata --no-deps --format-version 1 | jq -r '.packages[0].version')"
if [[ -z "$VERSION" || "$VERSION" == "null" ]]; then
    echo "error: cannot read the package version from Cargo.toml" >&2
    exit 1
fi

DIST="$ROOT/dist"
rm -rf "$DIST"
mkdir -p "$DIST"

step() { printf '\n==> %s\n' "$*"; }

step "Building release binaries (Linux)"
cargo build --release --locked

stage="$(mktemp -d)"
dl_dir="$(mktemp -d)"
trap 'rm -rf "$stage" "$dl_dir"' EXIT

install -m 0755 target/release/span "$stage/span"
install -m 0755 target/release/span-gui "$stage/span-gui"
install -m 0644 LICENSE README.md CHANGELOG.md "$stage/"

# --- Bundled runtimes (pinned in runtimes.json) ---------------------
# Layout contract (must match src/platform/runtime.rs detector):
#   runtimes/bin/cloudflared
#   runtimes/supergateway/            (npm global prefix; bin/ inside)
#   runtimes/node-v<ver>-<plat>/      (bin/node inside, except Windows)
PIN_NODE="$(jq -r .node_version "$ROOT/runtimes.json")"
PIN_SUPERGATEWAY="$(jq -r .supergateway_version "$ROOT/runtimes.json")"
PIN_SUPERGATEWAY_SHA512="$(jq -r .supergateway_tarball_sha512_b64 "$ROOT/runtimes.json")"
PIN_CLOUDFLARED="$(jq -r .cloudflared_version "$ROOT/runtimes.json")"
PIN_CLOUDFLARED_SHA256="$(jq -r .cloudflared_linux_amd64_sha256 "$ROOT/runtimes.json")"

verify_supergateway_tarball() {
    local actual
    actual="$(openssl dgst -sha512 -binary "$1" | base64 -w0)"
    if [ "$actual" != "$PIN_SUPERGATEWAY_SHA512" ]; then
        echo "error: supergateway tarball sha512 mismatch (pinned in runtimes.json)" >&2
        exit 1
    fi
}

fetch_supergateway_tarball() {
    curl -fsSL "https://registry.npmjs.org/supergateway/-/supergateway-${PIN_SUPERGATEWAY}.tgz" -o "$1"
    verify_supergateway_tarball "$1"
}

bundle_linux_runtimes() {
    local dest="$1/runtimes"
    mkdir -p "$dest/bin"
    step "Bundling Node v${PIN_NODE} (linux-x64, sha256-verified)"
    local node_tar="node-v${PIN_NODE}-linux-x64.tar.xz"
    curl -fsSL "https://nodejs.org/dist/v${PIN_NODE}/${node_tar}" -o "$dl_dir/${node_tar}"
    curl -fsSL "https://nodejs.org/dist/v${PIN_NODE}/SHASUMS256.txt" -o "$dl_dir/node-shasums.txt"
    (cd "$dl_dir" && grep " ${node_tar}\$" node-shasums.txt | sha256sum -c -)
    mkdir -p "$dest/node-v${PIN_NODE}-linux-x64"
    tar -xJf "$dl_dir/${node_tar}" -C "$dest/node-v${PIN_NODE}-linux-x64" --strip-components=1
    step "Bundling supergateway ${PIN_SUPERGATEWAY} (npm prefix, sha512-pinned)"
    fetch_supergateway_tarball "$dl_dir/supergateway-${PIN_SUPERGATEWAY}.tgz"
    npm install -g --ignore-scripts --prefix "$dest/supergateway" "$dl_dir/supergateway-${PIN_SUPERGATEWAY}.tgz"
    step "Bundling cloudflared ${PIN_CLOUDFLARED} (linux-amd64)"
    curl -fsSL "https://github.com/cloudflare/cloudflared/releases/download/${PIN_CLOUDFLARED}/cloudflared-linux-amd64" -o "$dest/bin/cloudflared"
    echo "${PIN_CLOUDFLARED_SHA256}  $dest/bin/cloudflared" | sha256sum -c -
    chmod +x "$dest/bin/cloudflared"
}

bundle_linux_runtimes "$stage"

step "Packing Linux tarball"
tar -C "$stage" --owner=0 --group=0 --numeric-owner \
    -czf "$DIST/span-${VERSION}-linux-x86_64.tar.gz" .

step "Building Debian package (cargo-deb)"
need cargo-deb
cargo deb --no-build --locked
DEB="$(find target/debian -maxdepth 1 -name "span_${VERSION}-*_*.deb" -print -quit)"
if [[ -z "$DEB" ]]; then
    echo "error: cargo-deb did not produce target/debian/span_${VERSION}-*.deb" >&2
    exit 1
fi
cp "$DEB" "$DIST/"

if command -v cargo-xwin >/dev/null 2>&1 && rustup target list --installed 2>/dev/null | grep -qx 'x86_64-pc-windows-msvc'; then
    step "Cross-building release binaries (Windows MSVC)"
    RUSTFLAGS="-C target-feature=+crt-static" cargo xwin build --release --locked --target x86_64-pc-windows-msvc

    win_stage="$(mktemp -d)"
    trap 'rm -rf "$stage" "$win_stage" "$dl_dir"' EXIT
    install -m 0755 target/x86_64-pc-windows-msvc/release/span.exe "$win_stage/span.exe"
    install -m 0755 target/x86_64-pc-windows-msvc/release/span-gui.exe "$win_stage/span-gui.exe"
    install -m 0644 LICENSE README.md CHANGELOG.md "$win_stage/"
    # NOTE: the Windows zip's bundled runtimes are assembled in CI
    # (.github/workflows/release.yml, windows-latest with real npm);
    # a Linux-side npm prefix would have the wrong layout for Win32.

    step "Packing Windows zip"
    need zip
    (cd "$win_stage" && zip -q -X -9 "$DIST/span-${VERSION}-windows-x86_64.zip" ./*)
else
    echo "==> Skipping Windows cross-build (cargo-xwin/target unavailable; CI builds Windows natively)"
fi

step "Writing checksums"
(cd "$DIST" && sha256sum ./* > SHA256SUMS)

printf '\nArtifacts in %s:\n' "$DIST"
ls -lh "$DIST"
