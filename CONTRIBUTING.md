# Contributing to Span

Thank you for contributing to **Span**! This project aims to stay small, honest, portable, and welcoming across Linux, macOS, Windows, and WSL2.

## Development Setup

1. **Rust toolchain (`1.89+`, Edition 2024):**
   ```bash
   rustup component add rustfmt clippy
   ```
2. **Recommended DX tools:**
   - [`just`](https://github.com/casey/just) — project command runner (`just --list`)
   - [`watchexec`](https://github.com/watchexec/watchexec) — event-driven rebuild & restart during development
   - [`cargo-xwin`](https://github.com/rust-cross/cargo-xwin) — cross-compile & typecheck Windows targets from Linux/WSL

## Common Commands

```bash
just --list     # Show all recipes
just run        # Build and launch once (cargo run)
just dev        # Auto-rebuild and restart GUI on file changes (watchexec / fallback)
just dev-win    # Cross-build and relaunch Windows .exe from WSL
just lint       # cargo fmt --check + cargo clippy --all-targets -- -D warnings
just test       # cargo test (runs offline using local loopback mocks)
just check      # lint + test + cargo xwin check (when available)
just release    # Build release binaries into dist/
```

## Architecture

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | CLI flags (`--minimized`, `--config`), `SingleInstance` acquisition, app bootstrap |
| `src/app.rs` | `cpui::App` UI (`Overview`, `Setup`, `Preflight`, `Logs` tabs), tray sync, async triggers |
| `src/config.rs` | `AppConfig` (`config.toml`), JSONC `servers.json` route parser, starter generator |
| `src/platform/` | Target discovery (Native & WSL2), preflight checks, OS file/URL opener |
| `src/oauth/` | Built-in RFC 9728 / 8414 / 7591 + PKCE (`S256`) reverse proxy & secret store |
| `src/supervisor/` | Process-tree lifecycle (`JobObject` on Windows, `setsid`/PGID on Unix, WSL run-ID cleanup) |

## Pull Request Guidelines

- Run `just check` before opening a PR (`cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` must pass with zero warnings).
- Keep UI logic non-blocking: any subprocess inspection, preflight check, or service startup must run off the GUI thread and notify via `Waker`.
- Respect the [Span Product Vision & Handoff Brief](docs/brainstorming/2026-12-12-span-vision-and-handoff.md) so the CLI/core stays cleanly separated from GUI presentation.
- Avoid hardcoded personal paths or brand lock-in; all new tests must run offline without external network calls.
