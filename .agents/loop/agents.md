# Span Loop — Agent Roster & Model Routing

Regenerate the inventory before routing: `scripts/loop-models.sh`
→ `.agents/loop/model-inventory.json` (OpenCode catalog, agy models,
agy quota windows, agy settings model/planner). Catalog presence ≠
entitlement; only models proven in-session are pinned in agent files.

## Tiers

| Tier | Use for | OpenCode (this host) | Antigravity `agy` |
|---|---|---|---|
| S — scout/collect | status, inventory, lesson digest, formatting findings | `opencode/muse-ember-1.1-free` (proven, current session) | `gemini-4-hydrogen-low` / `gemini-4-carbon-low`, `--effort low` |
| M — builder | repair slices, test writing, docs | inherit session model (proven fallback: muse-ember) | `claude-sonnet-5-5-medium`, `--effort medium`; alt `gemini-4-neon-medium` |
| L — judge/auditor | security audit, reward judging, architecture calls | strongest available per inventory (catalog lists e.g. `anthropic/claude-sonnet-5-5`; verify before pinning) | `claude-opus-5-5-high` (matches agy settings orchestrator/planner), `--effort high`; alt `gemini-pro-orchestrator-neon` |

Observed 2026-12-14: agy settings model = Gemini 4 Hydrogen (High),
planner = Claude Opus 5.5 (High). Quotas at inventory time: Gemini
5h ≈ 1% left, Claude/GPT 5h = 0% left (reset same day) — quota windows
move fast, which is exactly why routing must check `agy usage` each run.

## Quota-aware routing rules

1. Run `agy usage` (inside loop-models.sh). If a 5h window is at 0%,
   route Tier-S/M work to OpenCode free models; reserve agy for L tier.
2. If weekly < 20%, agy only for L-tier judge/auditor episodes.
3. Never pin an agent `.md` to a model that inventory has not shown;
   pinning format per tool: OpenCode agents use frontmatter `model:`,
   agy uses `--model "<name>" --effort <level> -p ...` one-shot or
   `--mode plan|auto|accept-edits` interactive.
4. Scout work is script-first (gate/models/status scripts, codebase
   graph queries), LLM-second. Deterministic output beats model calls.

## Roster (see program.md for the loop each role serves)

| Agent | OC file | agy equivalent | Tier |
|---|---|---|---|
| Orchestrator/Judge | `.opencode/agent/span-orchestrator.md` | orchestrator model, `--mode plan` | L |
| Cartographer | `span-cartographer.md` | hydrogen-low, effort low | S |
| Test Engineer | `span-test-engineer.md` | neon-medium, effort medium | M |
| Repair Agent | `span-repair.md` | sonnet-5-5-medium, effort medium | M |
| Platform Engineer | `span-platform.md` | sonnet-5-5-medium/high (process/WSL slices) | M |
| Security Auditor | `span-security-auditor.md` | claude-opus-5-5-high, effort high | L |
| Release/Docs | `span-release.md` | hydrogen-medium, effort low/medium | S/M |
| Critic (debate) | `span-critic.md` | claude-opus-5-5-high / gemini-4-neon-high, effort high | L |
| Guardian (philosophy/DX/UX) | `span-guardian.md` | claude-opus-5-5-high / gemini-4-neon-high, effort high | L |
| Measurer | `scripts/loop-metrics.sh` (deterministic, no LLM) | same script via shell | S |

Council lane (large/risky slices only): Proposal → Critic + Guardian debate
→ Binding Compromise → Dual verification. See program.md v2.

Mirrored in agy automatically: agy expands `.agents/skills/span-loop`
and reads `GEMINI.md`→`AGENTS.md` pointers; same program.md, lessons,
and gate scripts are the shared state. No per-tool fork of the protocol.
