# Span Loop — Current Task Queue

## Episode 0 — Baseline (this session)
- [x] Index repo in codebase-memory (`home-dev-project-span`)
- [x] Build loop artifacts (program, agents+routing, patterns, gates, skills/agents for OC+agy)
- [x] Baseline fast gate recorded in rl_lessons.jsonl (51 passed, container env)
- Scope: `.agents/loop/**`, `scripts/loop-*.sh`, `AGENTS.md`, `GEMINI.md`,
  `.agents/skills/span-loop/**`, `.opencode/agent/span-*.md`
- Frozen/sealed: `scripts/loop-gate.sh`, `scripts/loop-models.sh`

## Episode 1 — Tunnel status probe (DONE, reward +2, uncommitted)
- [x] tunnel_health helper + wiring; 4 frozen tests red→green; gate 55 passed;
      live smoke with rebuilt binary shows tunnel running.
- Pending: reinstall `~/.local/bin/span` + supervisor restart (changes tunnel URL).
- Defect: `span status` reports tunnel `unhealthy (127.0.0.1:0 ...)`
  while tunnel is healthy (`src/cli/inspect.rs` `port_for` returns 0,
  `live()` requires port > 0).
- Scope: `src/cli/inspect.rs` only.
- Freeze-first: unit tests for extracted pure merge logic —
  tunnel + url present ⇒ running; tunnel running + no url ⇒ unhealthy
  with accurate detail (no fake port); starting ⇒ starting.
- Primary metric: new unit tests pass; no "127.0.0.1:0" detail path.

## Episode 2 — Persist internal API key (DONE, reward +2)
- [x] `load_or_create_internal_key` in `src/supervisor/stack.rs`, wired in
  `StackController::new`; 3 frozen tests red(E0425)→green; gate 58 passed.
- Deferred (Ep2b): explicit rotate — needs supergateway/proxy restart
  semantics (proxy holds in-memory key snapshot). Auditor verdict pending.
- Defect was: key rotates every start → external consumers (Gemini CLI)
  need re-sync workaround. Persist 0600 like passcode; explicit rotate.
- Scope: `src/supervisor/stack.rs`, `src/state.rs` (or config dir helper).

## Episode 3 — Refresh-token persistent linking
- Defect: `exchange_refresh` never extends refresh expiry.
- Scope: `src/oauth/store.rs` + tests.

## Later (abyss queue, from audit)
- config.toml written by CLI (`span config init`)
- typed errors per module; lock() helper (49 sites)
- Mode enum LocalOnly/TunnelOAuth; TunnelProvider Quick|Named
- Split app.rs / stack.rs / proxy.rs behind characterization tests
- proptest invariants (JSONC stripper, redirect URI, OAuth state machine);
  cargo-fuzz targets; mutants baseline ratchet in CI
