#!/usr/bin/env bash
# Span loop model inventory (SEALED harness). Regenerate before routing:
#   scripts/loop-models.sh
# Writes .agents/loop/model-inventory.json. Listing != entitlement:
# only models proven in-session are pinned in agent files.
set -u
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT=".agents/loop/model-inventory.json"
mkdir -p .agents/loop

OC_TMP="$(mktemp)"; AGY_TMP="$(mktemp)"; USAGE_TMP="$(mktemp)"
trap 'rm -f "$OC_TMP" "$AGY_TMP" "$USAGE_TMP"' EXIT

timeout 60 opencode models >"$OC_TMP" 2>/dev/null || true
timeout 60 agy models >"$AGY_TMP" 2>/dev/null || true
timeout 30 agy usage >"$USAGE_TMP" 2>/dev/null || true

python3 - "$OC_TMP" "$AGY_TMP" "$USAGE_TMP" "$OUT" <<'PY'
import json, sys
from datetime import datetime, timezone
from pathlib import Path

oc = [l.strip() for l in Path(sys.argv[1]).read_text(errors="ignore").splitlines() if "/" in l]
agy = []
for line in Path(sys.argv[2]).read_text(errors="ignore").splitlines():
    parts = line.split()
    if len(parts) >= 2 and ("Gemini" in line or "Claude" in line or "Orchestrator" in line or "GPT" in line):
        agy.append(parts[0])
usage = [l.strip() for l in Path(sys.argv[3]).read_text(errors="ignore").splitlines() if l.strip()]
settings = {}
try:
    s = json.loads((Path.home() / ".gemini/antigravity-cli/settings.json").read_text())
    settings = {"model": s.get("model"), "orchestrator_planner": (s.get("orchestrator") or {}).get("planner")}
except Exception:
    pass

inv = {
    "generated_at": datetime.now(timezone.utc).isoformat(),
    "host": "this host (regenerate per host)",
    "opencode": {
        "catalog_count": len(oc),
        "free_tier_candidates": [m for m in oc if m.startswith("opencode/")],
        "proven_in_session": ["opencode/muse-ember-1.1-free"],
        "note": "catalog presence is not entitlement; verify before pinning",
    },
    "antigravity_agy": {
        "models": agy,
        "settings": settings,
        "usage": usage,
        "note": "check 5h quota windows before routing scout work here",
    },
}
Path(sys.argv[4]).write_text(json.dumps(inv, indent=2) + "\n")
print(f"inventory: opencode catalog={len(oc)} free-candidates={len(inv['opencode']['free_tier_candidates'])} agy models={len(agy)}")
print(f"agy settings model={settings.get('model')} planner={settings.get('orchestrator_planner')}")
for u in usage[:4]:
    print("usage:", u)
PY
