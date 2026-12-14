# Span Loop — Learned Patterns

Promote a lesson here after it repeats ≥3 times, or immediately when it
is proven by a passing episode (mark PROVEN with episode id).

## Proven

- [secrets] Secret writes are atomic temp+fsync+rename with 0600 at
  create and symlink rejection at the final path; corrupt persisted
  state fails loudly with a .corrupt-<ts> backup, never silent-empty.
  PROVEN ep6 (write_secret_file + load_or_init).
- [secrets] A persisted secret file must be re-tightened (0600) on
  every load — otherwise a hand-seeded loose file stays loose forever
  once rotation stops self-healing it. PROVEN ep2b. Bounded reads and
  propagated IO errors (no silent rotate on error) ride along.
- [testing] Mock-upstream + raw HTTP tests give deterministic OAuth
  coverage without network (pattern already in `src/oauth/proxy.rs` tests). PROVEN pre-loop.
- [platform] One shared PATH prefix for detection AND spawn
  (`wsl_shell_path_prefix`) — detection must predict launch. PROVEN pre-loop.
- [status] Health is probed from the service's own signal (tunnel =
  assigned public URL), never inferred from loopback ports it does
  not have. Pure merge helpers make this unit-testable. PROVEN ep1
  (`tunnel_health` in `src/cli/inspect.rs`).

- [process] Freeze = fmt-clean tests in their own commit BEFORE
  repair (Ep3: test-engineer skipped fmt, orchestrator fmt pass was
  whitespace-only but muddies the freeze). From Ep4 the Test Engineer
  formats before freezing. PROVEN ep3 (freeze commit 23f3e65 worked:
  red-by-assertion on base, repair agent touched zero test lines).

- [oauth] Sliding refresh expiry needs an absolute lifetime cap:
  unbounded sliding makes a leaked refresh token everlasting
  (undetected coexistence with the legit client). Candidate from
  Ep3 audit (medium); fix episode adds issued_at + max-age rejection.

## Candidates (from audit, unproven until an episode passes)

- [config] Anything the supervisor rotates silently at start breaks
  every external consumer. Internal API key: persisted load-or-create
  (0600, passcode pattern) — PROVEN ep2 (`load_or_create_internal_key`).
  Explicit rotation still candidate: must restart supergateway+proxy.
- [errors] New code returns typed errors; `Result<_, String>` and
  `lock().unwrap()` are review blockers in touched files.
- [oauth] Refresh tokens must not rotate and their expiry must extend
  on use (persistent linking for Gemini/ChatGPT-class clients).
- [process] Native targets exec directly without a shell; shell only
  for WSL/Windows process-tree realities.
