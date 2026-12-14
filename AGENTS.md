# Span — Agent Context

Local-first Rust bridge: supervises supergateway (:8000) + built-in
OAuth 2.1 proxy (:8002) + cloudflared quick tunnel, CLI-first, GUI
(Span Desktop, cpui) is presentation only over the same core.

## Build / gate (use these, don't invent)

```bash
just check                                   # fmt + clippy + test (host toolchain)
just headless                                # cargo build --release --no-default-features
cargo test --no-default-features             # headless core tests
./scripts/loop-gate.sh                       # loop fast gate (fmt/clippy/test headless)
./scripts/loop-gate.sh full                  # + release build, mutants if installed
./scripts/verify.sh all                      # pinned container matrix (CI parity)
```

## Map

- `src/cli/` commands (status/doctor/start/stop/logs/ui), `src/state.rs`
  supervisor state-file IPC, `src/supervisor/` stack + process tree,
  `src/platform/` Native/WSL detect + preflight, `src/oauth/` RFC 9728/
  8414/7591 + PKCE proxy & store, `src/config.rs` config.toml +
  servers.json parsing, `src/app.rs` GUI (never put lifecycle logic here).

## Rules

- Closed-loop development: follow `.agents/loop/program.md`
  (reward, frozen tests, sealed harness, one slice per episode).
- Never hardcode secrets/paths of this host in repo files; runtime
  secrets live in the OS config dir `span/` with 0600 files.
- Behavior changes need tests first (frozen per episode); refactors
  need characterization tests that pass on base.
- No `Result<_, String>` / new `.unwrap()` in touched code; GUI and
  CLI must keep parity through the shared core.
- Git: `git status` first; scoped adds; no destructive commands;
  identity is `sandikodev` for this repo.
