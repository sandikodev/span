---
name: span-loop
description: Run the slim Span development loop (freeze tests first for behavior changes, one scoped slice, deterministic gate, scoped commit). Use for any bugfix, refactor, or feature on the Span codebase in OpenCode or Antigravity (agy). The full protocol lives in .agents/loop/program.md — read it first.
---

Read `.agents/loop/program.md` and follow it exactly: ingest
`current-task.md` + `patterns.md`, freeze tests before repair for
behavior changes, implement one scoped slice, run
`./scripts/loop-gate.sh`, review the diff (security-auditor pass
for spawn/tunnel/config/packaging slices), commit with scoped
adds. Never touch a live supervisor or live config dir during
verification.
