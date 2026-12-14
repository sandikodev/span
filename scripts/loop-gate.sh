#!/usr/bin/env bash
# Span loop gate harness (SEALED — see .agents/loop/program.md).
# Usage: scripts/loop-gate.sh [fast|full]
#
# This host intentionally has no C toolchain (linker `cc` missing), so the
# gate auto-selects: native cargo when cc exists, otherwise the pinned
# verification container via scripts/verify.sh (image span-verify:1.95).
# Prints one GATE line per check + a final SCOREBOARD json line.
# Exit 0 iff no hard check failed.
set -u
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MODE="${1:-fast}"
FAIL=0
LAST_OUT=""

if command -v cc >/dev/null 2>&1; then
  ENV=native
elif docker image inspect span-verify:1.95 >/dev/null 2>&1; then
  ENV=container
else
  echo "GATE env=FAIL (no cc and no span-verify:1.95 image; build with ./scripts/verify.sh image)"
  echo "SCOREBOARD {\"mode\":\"$MODE\",\"env\":\"none\",\"result\":\"fail\"}"
  exit 1
fi
echo "GATE env=$ENV"

check() { # name, command...
  local name="$1"; shift
  local out rc
  out="$("$@" 2>&1)"; rc=$?
  if [ $rc -eq 0 ]; then echo "GATE $name=pass"; else echo "GATE $name=FAIL"; echo "$out" | tail -30; FAIL=1; fi
  LAST_OUT="$out"
}

if [ "$ENV" = native ]; then
  check fmt cargo fmt --all -- --check
  check clippy cargo clippy --all-targets --no-default-features -- -D warnings
  check test cargo test --no-default-features
else
  check fmt ./scripts/verify.sh fmt
  check clippy ./scripts/verify.sh clippy
  check test ./scripts/verify.sh test
fi

TEST_PASSED=$(printf '%s' "$LAST_OUT" | grep -oE '[0-9]+ passed' | awk '{s+=$1} END {print s+0}')
TEST_FAILED=$(printf '%s' "$LAST_OUT" | grep -oE '[0-9]+ failed' | awk '{s+=$1} END {print s+0}')

MUTANTS=skip-not-installed
if [ "$MODE" = "full" ]; then
  if [ "$ENV" = native ]; then
    check build-headless cargo build --release --no-default-features
  else
    check build-headless ./scripts/verify.sh headless
  fi
  if command -v cargo-mutants >/dev/null 2>&1; then
    check mutants cargo mutants --in-diff HEAD --no-shuffle
    MUTANTS=ran
  fi
fi

echo "SCOREBOARD {\"mode\":\"$MODE\",\"env\":\"$ENV\",\"tests_passed\":$TEST_PASSED,\"tests_failed\":$TEST_FAILED,\"mutants\":\"$MUTANTS\",\"result\":\"$([ $FAIL -eq 0 ] && echo pass || echo fail)\"}"
exit $FAIL
