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

## Episode 2b — Internal-key hardening (DONE, reward +2 CONFIRMED)
- [x] Auditor verdict on Ep2: pass-with-notes (1 medium, 5 low, 2 info).
  Fixed medium+2 lows: chmod 0600 self-heal on load, 4096B bounded
  read, IO errors propagate (no silent rotate). 3 tests red→green; gate 61.
- [x] Independent re-audit (Ep2b diff): **confirm+2, Ep2 medium CLOSED**,
  no upgrade to +5 (full gate/mutants not run; auditor ≠ judge).
- [x] agy second opinion (Gemini 4 Neon High, diff-embedded prompt):
  PASS-WITH-NOTES, medium CLOSED — converges with OC auditor.
- [ ] Ep2c queue (residual lows, both auditors): symlink_metadata reject
  symlinks / open O_NOFOLLOW+fchmod (incl. dangling-symlink != missing);
  hard-bounded read via handle is_file + take(4097) (stat-then-read
  race, FIFO/dev-zero); chmod only if mode&0o077!=0 then re-stat;
  interior control-char/whitespace validation; non-UTF8 fixture test;
  TOCTOU create_new, WSL staged key via stdin, config.rs create
  window (mode 0600 at open), weak-key validation, explicit rotate
  w/ service restart.
- [ ] PROCESS from Ep3: commit frozen tests as their own first commit
  (sha256 freeze broke under cargo fmt reflow in Ep2b).

## Episode 3 — DONE (reward +2 CONFIRMED by audit)
- [x] Frozen tests committed `23f3e65`; span-repair impl (+3 lines,
  `store.rs` exchange_refresh sliding expiry); orchestrator fmt pass
  (whitespace-only in frozen tests); orchestrator gate verified: 64 passed.
- [x] Security audit: **confirm+2 pass-with-notes** — validation order,
  persistence, revocation interplay all correct; frozen tests intact
  modulo fmt whitespace; no scope creep.
- [ ] Ep3b: absolute refresh lifetime cap — add `issued_at` to
  TokenRecord (serde-default backcompat), reject in exchange_refresh
  beyond max age (90d-1y TBD) even if sliding expiry is fresh;
  rotation+reuse-detection as separate later episode. Also low:
  log/rollback on save() failure (currently fail-closed swallow).
- Process rule from Ep3: Test Engineer fmts BEFORE freeze commit (Ep4+).

## Council v2 — implemented; Ep3b pilot debate IN FLIGHT (2026-12-14)
- [x] program.md v2 tiered council lane + anti-theater evidence rules +
  anti-overengineering taxes + metrics hierarchy (committed 73f6d55).
- [x] span-critic + span-guardian agents; loop-metrics.sh Measurer
  (scoreboard: 5 episodes, rewards {0:1,+2:4}, tests 51->64, ahead 10).
- [x] Critic verdict: REJECT proposal as written. Fatal flaw: existing
  tokens have issued_at=0 (serde default) -> 90d cap would instantly
  kill every persisted Gemini/ChatGPT link at upgrade. Minimal variant:
  MAX=6*REFRESH_TTL (180d), issued_at==0 grace-stamped once on first
  successful refresh (immutable after), sliding clamped to issued+MAX,
  cap-reject REMOVES record, single now sample, JSON-seeded frozen
  tests (compile+assert-red on base, cases 1-6).
- [x] Guardian verdict: VETO as written (migration honesty +
  silent rejection violates honest diagnostics); PASS finite-cap
  concept subject to 7 constraints (365d preferred/180d floor,
  effective-issued migration formula, doctor signaling in-episode).
- [x] **Binding Compromise (orchestrator):** MAX=6*REFRESH_TTL (180d
  derived; 90d rejected arbitrary+quarterly friction, 365d deferred
  pending evidence); effective_issued = issued_at==0 ?
  expires_at.saturating_sub(REFRESH_TTL) : issued_at, materialized on
  load (Guardian formula over stamp-now: idempotent pre-save);
  issued_at set for access+refresh at exchange, immutable across
  sliding; single now; cap check before extension/access; sliding
  clamped min(now+TTL, effective+MAX); cap-reject removes record,
  distinct description, code invalid_grant; NO rotation; doctor
  aggregate summary in store.rs + CLI doctor item (Warning if
  legacy>0 or nearest<30d; omitted if no tokens/Disabled; aggregates
  only, raw read no mutation); frozen tests fmt-clean incl.
  JSON-seeded legacy/cap cases + doctor-helper pure test.
- [x] Test Engineer freeze complete (8 tests, fmt-clean) -> committed
  `14b677e` (cap-reject/clamp assertion-RED on base; legacy/future
  characterization green; helper tests compile-RED as spec'd).
- [x] span-repair implemented (store.rs cap+migration+summary API,
  inspect.rs doctor item); zero test lines touched; orchestrator gate
  re-verified PASS 72; live doctor smoke on real state shows Warning
  aggregate (3 legacy tokens, nearest deadline 179d, no secrets).
- [x] Ep3b security audit: **confirm+2 pass-with-notes** — Ep3 medium
  (unbounded sliding) CLOSED in all paths; frozen tests byte-identical;
  doctor aggregates-only; scope clean. Residual lows -> Ep3c:
  access token at boundary outlives cap <=24h (clamp access expiry to
  deadline); non-saturating `now+TTL` at store.rs:338 / inspect.rs:579.
  Auditor could not run gate first-hand (host no cc); 72-passed gate is
  orchestrator container-verified.


## Episode 3 — IN FLIGHT (multi-agent dispatch, 2026-12-14)
Orchestrator = main session. Dispatched in parallel (non-overlapping scopes):
- span-cartographer `ses_d8bbeb22dffenbA7oXmBpMX4hE` — Ep3 evidence packet (read-only)
- span-test-engineer `ses_d8bbeb224ffeJRrEvZ7tuPwi7m` — freeze tests in src/oauth/store.rs ONLY (red on base expected for expiry test)
- span-security-auditor `ses_d8bbeb20affeq1Ojf1ffcS3ixi` — re-audit Ep2b commit c306026 (read-only)
- agy lane `sh_274414df9001NF3IZS4ClAocRh` — FAILED fast: --effort unsupported for Claude Opus 5.5 (High) (effort is baked into claude-opus-5-5-high variant IDs; --effort is Gemini-family only)
- agy lane RETRY `sh_274418a17001H1Lkjs2QFuns0e` — FAILED 429: Claude/GPT 5h quota exhausted (resets ~1h)
- agy lane RETRY2 `sh_27441ca03001ET0KebHoyp7gxs` — FAILED: plan-mode headless auto-denied shell permission (git show), no output
- agy lane RETRY3 `sh_2744229fc001wgDd1XAbHfGmXI` — diff embedded in prompt (zero shell needed), `--model gemini-4-neon-high --mode plan` → /tmp/opencode/agy-ep2b-audit.txt
Frozen: tests committed `23f3e65` (extends_expiry RED on base by assertion; 2 characterization green).
Repair: span-repair `ses_d8bbd5da8ffeiHZ9Bot5C5rBkx` dispatched — exchange_refresh sliding expiry only, no test edits.
Pending: Ep2b re-audits (OC auditor + agy lane), then gate verification by orchestrator + reward.

## Episode 3 — Refresh-token persistent linking
- Defect: `exchange_refresh` never extends refresh expiry.
- Scope: `src/oauth/store.rs` + tests.
- Frozen tests (Ep3 freeze, in `src/oauth/store.rs` `#[cfg(test)] mod tests`):
  helper `store_with_refresh_token` L446-481; `test_refresh_extends_expiry`
  L540-581 (RED on base); `test_refresh_expired_still_rejected` L583-598 and
  `test_refresh_unknown_still_rejected` L600-610 (characterization, green on base).

## Episode 4 — Key-load + access-clamp hardening (DONE, reward +2 ceiling)
- [x] Ep3c: access expiry clamped to absolute deadline; saturating_add
  in store clamp/access + inspect doctor window.
- [x] Ep2c-core: symlink reject (incl dangling), handle bounded read
  take(4097)+is_file, non-UTF8/interior-ws reject, conditional fchmod
  + re-stat verify. 5 tests red->green; orchestrator gate 77 passed.
- [x] Ep4 audit: **confirm+2** (Ep2c static-symlink/unbounded class +
  Ep3c access-outlive closed prospectively; residuals -> Ep2c-rest/Ep4b).
- [x] Ep4b micro-batch: printable-ASCII key validation, unconditional
  permission verify, honest expires_in, saturating sweep, cfg(unix)
  test gates. Ep5: `span config init` (+integration tests). Ep6:
  atomic write_secret_file (0600-at-create, symlink reject, fsync+
  rename) + corrupt oauth-state loud backup/error. Batch gate: 84 passed.
- [ ] Deep-sweep mediums -> Ep7: DCR eviction abuse (no evict on
  unauthenticated register), passcode throttle + CSRF/code caps +
  weak-passcode floor. Lows: process.rs env-name validation, WSL stop
  script quoting/pid validation, /tmp predictable files, redirect-uri
  userinfo parse, forwarded body caps, tunnel extra_args denylist,
  stop --force TOCTOU re-verify, lifecycle --servers forwarding.
- Deep sweep (2026-12-14, 4 mediums) -> Ep6 queue: DCR eviction abuse,
  passcode throttle + CSRF/code map caps + weak-passcode floor,
  write_secret_file atomic 0600-at-create + oauth-state corrupt-loud.


## Episode 6b — Passcode/corrupt-state honesty (DONE, reward +2 ceiling)
- [x] Backup rename result reported honestly + unique names + 0600 backup;
  state parsed before passcode generation; passcode loader: symlink
  refuse, generate only NotFound/blank, other errors loud;
  cap boundary now>=deadline; parent-dir fsync; config-init create_new.
  Gate: 88 passed. Ep7 (sweep mediums): DCR no-evict + bounds/rate-limit,
  passcode throttle + CSRF/code caps + weak-passcode floor.


## Episode 6c — Passcode-loader parity (DONE, reward +2 ceiling)
- [x] Handle-based bounded passcode load (regular-file, take(4097),
  conditional fchmod + verify), honest backup-chmod reporting in
  corrupt-state error, config-init partial-write cleanup. Gate: 90 passed.

## Episode 6d — Passcode verify parity (DONE, reward +2 ceiling)
- [x] Ep6c audit: confirm+2. Hoisted unconditional 0600 verify in
  passcode loader (exact parity with key loader); honest config-init
  cleanup reporting; doc qualifications. Test red->green; gate 91.
- [ ] Next: Ep7 (DCR no-evict-on-unauthenticated-register + bounds,
  passcode throttle/backoff + CSRF/code map caps + passcode floor).

## Episode 7 — DependencyProvider + span setup (DONE, reward +2 ceiling)
- [x] runtime.rs: detect (system/user-local/managed), managed install
  (cloudflared pinned+digest, Node SHASUMS-verified, supergateway npm
  prefix), ensure_managed_path at cli/gui entry. `span setup
  [--install-missing] [--json]`. Gate 98 passed.
- [ ] Live clean-machine download test (release dry-run); GUI install button.

## Episode 8 — Named tunnel (DONE, reward +2 ceiling)
- [x] tunnel_token_file/tunnel_hostname config, tunnel_args builder,
  token-mode Running+hostname in start_tunnel, doctor Named-tunnel
  item, `span tunnel login`. Tests: 3 tunnel_args. Gate 101 passed.
- [ ] Live named E2E with real Cloudflare token (release dry-run).
- [ ] GUI buttons for setup/login (deferred; CLI wizard v1 shipped).

## Episode 7b — Council reconciliation + Windows E2E (DONE, reward +2 ceiling)
- [x] Critic REJECT + Guardian CONDITIONAL PASS (11 vetoes) -> Binding
  Compromise implemented: missing-only PATH precedence, integrity-pinned
  supergateway tarball, Node staging extract, honest doctor remediation,
  Node<20 warning, starter demo dirs (route stays /), config-init writes
  starter servers too, uninstall exit2+preserved-external, wizard guards
  (WSL banner, starter no-clobber, hostname warning, Start gate).
- [x] Windows VM computer-use E2E (VNC): clean machine -> wizard ->
  managed install -> starter -> Start All -> Live + public URL verified
  externally (200 metadata / 401 unauth). Bugs found+fixed live:
  VCRUNTIME140 (crt-static), .cmd shim resolution (PATHEXT order + cmd /C).
- [ ] Ep7b audit dispatch; bundled release artifacts in packaging (next).

## Episode 9 — Doctor/display/help honesty (DONE, reward +2 ceiling)
- [x] Doctor: own-supervisor ports annotated Ok+pid (was misleading
  warning). Bare `span` on headless Linux: friendly CLI hint guard.
  info/status hint `span config init` when missing. --help examples.
  Gate 110 passed. NOTE: user terminal showed the STALE pre-Ep1 binary
  at ~/.local/bin/span — reinstall + supervisor restart required.

## Episode 7c — Ep7b audit BLOCK fixes (DONE, reward +2 ceiling)
- [x] Mediums closed in code: (1) supergateway tarball sha512-pinned +
  dependency tree manifest recorded at install, claim scoped;
  (2) version-aware Node gate (needs_managed_node, PATH-found set is
  major>=20 based); (3) Windows: node dist/index.js direct spawn
  bypassing cmd /C (PATHEXT order .exe>.cmd>.bat>bare);
  (4) uninstall preserved-vs-deleted classification incl. external
  passcode file, snapshot-before-delete, re-inspect, single envelope.
- [x] Lows: managed_candidate windows order via resolve_in_dirs,
  setup single-envelope on still-missing, config-init servers path
  via loaded config, GUI wizard native starter via create_new writer,
  per-user demo dir (0700), ep7.5 lesson correction noted in ep7.7.
- [x] Windows VM computer-use E2E (clean Win11): wizard -> managed
  install -> starter -> Start All -> Live + public URL verified
  externally (200/401). Live-found fixes: crt-static builds (no
  VCRUNTIME dep), .cmd shim resolution, starter route path.
- [ ] Ep7c re-audit dispatched `ses_d8ab3f05affezQVrU9vXp1YQF7`.

## Episode 7d — Audit low residuals (DONE, reward +2 ceiling)
- [x] cwd short-circuit removed; tree walk symlink-skip + size cap;
  manifest atomic; windows npm via node npm-cli.js; version-aware
  node pick in shim spawn; uninstall canonical classification +
  snapshot + re-inspect + tense; config-init loud parse; GUI starter
  create_new (native) / noclobber (WSL); per-user demo dir 0700;
  checksum wording scoped. Gate 117 passed, xwin clippy clean.
- [x] Ep7b re-audit: confirm+2 (withheld reward released at cap).
- [ ] Ep7d audit dispatch; Ep7 next (DCR eviction, passcode throttle).

## Episode 7e — Ep7d BLOCK closure (DONE, reward +2 ceiling)
- [x] resolve_in_dirs cwd clause REMOVED (Ep7d claim was false — see
  rl_lessons ep7.8 correction) + managed_candidate inside-dirs guard +
  cwd regression test (red->green).
- [x] same_executable: parent-equality required in filename fallback
  (other-dir same-name rejected, test extended).
- [x] build.rs: dynamic ref watching via git rev-parse --git-path +
  common-dir packed-refs (version hash verified current cff49e8).
- [x] Ep7e re-audit: **CONFIRM +2** — cwd closure + parent guard verified
  in code; Ep7d withheld reward RELEASED at +2 cap (not +5: no mutants).
- [ ] Residual lows queue (Ep7f candidates): bare-name fallback in
  command_for_program node pick (detect.rs:386) + WindowsNative spawn
  cwd search (process.rs:88); build.rs worktree/reftable watch comment
  overclaim; cwd regression test cleanup guard (detect.rs:591).
- [ ] Ep7 mediums next (DCR eviction, passcode throttle).
## Episode 7 - OAuth DCR cap / throttle / passcode floor (FROZEN)
- Frozen tests in src/oauth/store.rs (fmt-clean, fail-on-base qualified):
  test_register_client_does_not_evict_at_cap, test_register_client_bounds_metadata,
  test_passcode_throttle_locks_then_expires, test_load_or_init_rejects_short_passcode.
- Binding Compromise: critic P1/P2/P3-prime + guardian conditions (doctor
  passcode-length Error item flipping ok/exit, client-count warning near cap,
  throttle keyed by client_id only, floor 8 trimmed chars pre-cfg-unix).
- Scope: src/oauth/store.rs non-test, src/oauth/proxy.rs, src/cli/inspect.rs,
  README.md. Ep7f files separate. Host supervisor must NOT be restarted.

## Later (abyss queue, from audit)
- typed errors per module; lock() helper (49 sites)
- Mode enum LocalOnly/TunnelOAuth; TunnelProvider Quick|Named
- Split app.rs / stack.rs / proxy.rs behind characterization tests
- proptest invariants (JSONC stripper, redirect URI, OAuth state machine);
  cargo-fuzz targets; mutants baseline ratchet in CI

- Ep4/Ep4b/Ep5/Ep6 audits: confirm+2 (see rl_lessons ep4.5/ep6.5).
