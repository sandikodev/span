---
name: span-loop
description: Run the Span closed-loop agentic development cycle (ingest lessons → freeze tests → one scoped repair slice → deterministic cargo gates → adversarial review → reward & record). Use whenever working on the Span codebase in OpenCode or Antigravity (agy), for any bugfix, refactor, feature, or hardening task, whenever asked to improve robustness or run an episode, and whenever a slice is large/risky enough to need the tiered council debate (Critic + Guardian) before repair.
---

# Span Loop Skill

Execute `.agents/loop/program.md` exactly; this skill is only the
discovery trigger. Key points: ingest last 5 lessons in
`.agents/loop/rl_lessons.jsonl` + `patterns.md`; one scoped slice;
tests frozen before repair (Test Engineer owns them, Repair never
edits them); fast gate `scripts/loop-gate.sh`; reward +5/+2/−3/−5
per program.md, −5 means revert episode paths only; record the
episode and commit only on PASS. Model routing and token-economy
rules: `.agents/loop/agents.md` (check `scripts/loop-models.sh`
inventory + `agy usage` quotas before spending scarce windows).
Sealed files (gate scripts, frozen tests) changes require owner OK.
