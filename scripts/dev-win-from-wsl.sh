#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

WIN_LOCALAPPDATA="$(cmd.exe /c "echo %LOCALAPPDATA%" 2>/dev/null | tr -d '\r\n')"
if [ -z "$WIN_LOCALAPPDATA" ]; then
  echo "Error: could not resolve %LOCALAPPDATA% via cmd.exe" >&2
  exit 1
fi
WSL_STAGE_DIR="$(wslpath -u "$WIN_LOCALAPPDATA")/Temp"
mkdir -p "$WSL_STAGE_DIR"
STAGE_EXE="$WSL_STAGE_DIR/supergateway-tray-dev.exe"
WIN_STAGE_EXE="${WIN_LOCALAPPDATA}\\Temp\\supergateway-tray-dev.exe"

fingerprint() {
  find src assets Cargo.toml Cargo.lock -type f 2>/dev/null | sort | xargs sha256sum 2>/dev/null | sha256sum | awk '{print $1}'
}

build_and_launch() {
  local t0 t1
  t0="$(date +%s)"
  echo "[dev] Building Windows debug binary with cargo-xwin..."
  if ! cargo xwin build --target x86_64-pc-windows-msvc; then
    echo "[dev] Build failed; waiting for next change..."
    return 1
  fi
  t1="$(date +%s)"
  echo "[dev] Built in $((t1 - t0))s. Restarting Windows tray instance..."
  taskkill.exe /IM supergateway-tray-dev.exe /F >/dev/null 2>&1 || true
  sleep 0.3
  cp target/x86_64-pc-windows-msvc/debug/supergateway-tray.exe "$STAGE_EXE"
  local ps_escaped="${WIN_STAGE_EXE//\'/\'\'}"
  powershell.exe -NoProfile -NonInteractive -Command "Start-Process -FilePath '$ps_escaped'" >/dev/null
  echo "[dev] Launched $WIN_STAGE_EXE"
}

LAST=""
while true; do
  CUR="$(fingerprint)"
  if [ "$CUR" != "$LAST" ]; then
    LAST="$CUR"
    build_and_launch || true
  fi
  sleep 1
done
