#!/usr/bin/env bash
# Span loop Measurer (deterministic, zero LLM tokens).
# Reads the archived pre-simplify lessons + git + src sizes;
# writes .agents/loop/scoreboard.json
# and prints a compact human summary. Regenerate anytime; never hand-edit output.
set -u
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
python3 - <<'PY'
import json, subprocess
from collections import Counter
from pathlib import Path

def sh(*args):
    try:
        return subprocess.run(args, capture_output=True, text=True, timeout=30).stdout.strip()
    except Exception:
        return ""

lessons = []
for line in Path("docs/archive/rl-lessons-pre-simplify.jsonl").read_text().splitlines():
    line = line.strip()
    if line:
        try: lessons.append(json.loads(line))
        except Exception: pass

rewards = Counter(str(l.get("reward")) for l in lessons)
tests = [l.get("gate", {}).get("tests_passed") for l in lessons if isinstance(l.get("gate", {}).get("tests_passed"), int)]
src_files = sorted(Path("src").rglob("*.rs"), key=lambda p: -len(p.read_text(errors="ignore").splitlines()))
god = [(str(p), len(p.read_text(errors="ignore").splitlines())) for p in src_files[:5]]
unwrap = sh("grep", "-rn", r"\.unwrap()", "src", "--include=*.rs").count("\n") if sh("grep", "-rn", r"\.unwrap()", "src", "--include=*.rs") else 0

board = {
    "episodes": len(lessons),
    "rewards": dict(rewards),
    "tests_latest": tests[-1] if tests else None,
    "tests_delta_total": (tests[-1] - tests[0]) if len(tests) >= 2 else None,
    "commits_ahead_origin": sh("git", "rev-list", "--count", "origin/main..HEAD") or "unknown",
    "god_modules_loc": god,
    "unwrap_sites_src": unwrap,
    "note": "mutants kill-rate: not yet measured (baseline episode pending)",
}
Path(".agents/loop/scoreboard.json").write_text(json.dumps(board, indent=2) + "\n")
print(f"episodes={board['episodes']} rewards={dict(rewards)} tests={board['tests_latest']} (delta {board['tests_delta_total']}) ahead={board['commits_ahead_origin']}")
for f, n in god:
    print(f"LOC {n:5d} {f}")
print(f"unwrap_sites={unwrap}")
PY
