#!/usr/bin/env bash
#
# scripts/package-linux.sh — build the Linux release artifacts into dist/.
#
# Produces:
#   dist/span-<version>-linux-x86_64.tar.gz   portable CLI + GUI binaries
#   dist/span_<version>-1_amd64.deb           Debian/Ubuntu package (cargo-deb)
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
trap 'rm -rf "$stage"' EXIT

install -m 0755 target/release/span "$stage/span"
install -m 0755 target/release/span-gui "$stage/span-gui"
install -m 0644 LICENSE README.md CHANGELOG.md "$stage/"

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
    trap 'rm -rf "$stage" "$win_stage"' EXIT
    install -m 0755 target/x86_64-pc-windows-msvc/release/span.exe "$win_stage/span.exe"
    install -m 0755 target/x86_64-pc-windows-msvc/release/span-gui.exe "$win_stage/span-gui.exe"
    install -m 0644 LICENSE README.md CHANGELOG.md "$win_stage/"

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
