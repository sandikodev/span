#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

build_and_launch() {
  local win_localappdata wsl_stage_dir stage_exe win_stage_exe ps_escaped t0 t1
  win_localappdata="$(cmd.exe /c "echo %LOCALAPPDATA%" 2>/dev/null | tr -d '\r\n')"
  if [ -z "$win_localappdata" ]; then
    echo "Error: could not resolve %LOCALAPPDATA% via cmd.exe" >&2
    exit 1
  fi
  wsl_stage_dir="$(wslpath -u "$win_localappdata")/Temp"
  mkdir -p "$wsl_stage_dir"
  stage_exe="$wsl_stage_dir/supergateway-tray-dev.exe"
  win_stage_exe="${win_localappdata}\\Temp\\supergateway-tray-dev.exe"

  t0="$(date +%s)"
  echo "[dev-win] Building Windows debug binary with cargo-xwin..."
  if ! cargo xwin build --target x86_64-pc-windows-msvc; then
    echo "[dev-win] Build failed; waiting for next change..."
    return 1
  fi
  t1="$(date +%s)"
  echo "[dev-win] Built in $((t1 - t0))s. Restarting Windows tray instance..."
  taskkill.exe /IM supergateway-tray-dev.exe /F >/dev/null 2>&1 || true
  sleep 0.3
  cp target/x86_64-pc-windows-msvc/debug/supergateway-tray.exe "$stage_exe"
  ps_escaped="${win_stage_exe//\'/\'\'}"
  powershell.exe -NoProfile -NonInteractive -Command "Start-Process -FilePath '$ps_escaped'" >/dev/null
  echo "[dev-win] Launched $win_stage_exe"
}

if [ "${1:-}" = "--once" ]; then
  build_and_launch
  exit $?
fi

if command -v watchexec >/dev/null 2>&1; then
  echo "[dev-win] Watching src/, assets/, Cargo.toml via watchexec..."
  exec watchexec \
    --watch src \
    --watch assets \
    --watch Cargo.toml \
    --watch Cargo.lock \
    -- "$0" --once
fi

echo "[dev-win] Tip: install 'watchexec' for event-driven reload; falling back to 1s polling loop."

fingerprint() {
  find src assets Cargo.toml Cargo.lock -type f 2>/dev/null | sort | xargs sha256sum 2>/dev/null | sha256sum | awk '{print $1}'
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
