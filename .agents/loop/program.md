# Span — simple development loop

Span supervises supergateway + one tunnel provider, natively on
each OS, with runtimes bundled in release archives. It does not
wrap supergateway in any proxy of its own. Keep changes small,
honest, and gated. No council, no reward scores, no ceremony.

## The loop (per slice)

1. Read this file, `current-task.md`, and `patterns.md`.
2. Behavior change? Write the test first and freeze it (fmt-clean)
   before repairing. Refactor? Characterization tests that pass
   on the base first.
3. Implement ONE scoped slice. Keep the diff reviewable.
4. Run the gate: `./scripts/loop-gate.sh` (fast) must pass.
   For packaging/release changes also run `./scripts/verify.sh package`.
5. Read your own diff. For slices touching process spawn, tunnel
   handling, config/data deletion, or packaging, also get a
   security-auditor pass (subagent if available) — findings are
   fixed or explicitly deferred in `current-task.md`.
6. Commit with scoped path adds. Note notable changes in
   `CHANGELOG.md` `[Unreleased]`.

## Hard rules

- Never touch a live supervisor or live `~/.config/span` on a dev
  host during verification — use temp `HOME`/`XDG_*` dirs.
- Never hardcode host paths, IPs, ports, or secrets in repo files.
- Frozen tests are not edited by the repair step.
- Sealed files — `scripts/loop-gate.sh`, `scripts/loop-models.sh` —
  change only with explicit owner approval.
- Destructive git commands are forbidden; `git status` first,
  scoped adds, no exceptions.

## Gates

```bash
./scripts/loop-gate.sh        # fmt + clippy (headless) + tests, in container
./scripts/loop-gate.sh full   # + release headless build
./scripts/verify.sh run 'cargo clippy --all-targets -- -D warnings'   # GUI clippy
./scripts/verify.sh package   # dist/ artifacts incl. bundled runtimes
```

History: the pre-simplify multi-agent loop (20 episodes) is
archived at `docs/archive/rl-lessons-pre-simplify.jsonl` and on
branch `archive/oauth-proxy-v0.1`. It produced real hardening but
also steady complexity tax; this slim loop replaces it.
