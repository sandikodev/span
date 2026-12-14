<div align="center">

<img src="assets/brand/span-hero.gif" alt="Span — Animated Bridge Banner" width="760" />

<br />

<img src="assets/brand/span-logo.png" alt="Span Logo" width="84" />

# Span

**Your devices. Your agents. Your infrastructure. Your control.**

*A lightweight, local-first native Rust bridge connecting your computing environments, MCP servers, and AI workflows—without surrendering control of your machine. CLI-first and headless-capable; the desktop control center is an optional GUI over the same core.*

[![CI](https://github.com/sandikodev/span/actions/workflows/ci.yml/badge.svg)](https://github.com/sandikodev/span/actions/workflows/ci.yml)
[![Release](https://github.com/sandikodev/span/actions/workflows/release.yml/badge.svg)](https://github.com/sandikodev/span/actions/workflows/release.yml)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-CPUI%20Native-0ea5e9)](https://github.com/DEEIX-AI/cpui)
[![License: MIT](https://img.shields.io/badge/License-MIT-22c55e.svg)](LICENSE)

[Quick Start](#quick-start) · [CLI](#cli) · [Architecture](#architecture) · [Configuration](#configuration) · [Connecting a Client](#connecting-a-client) · [Roadmap & Vision](#roadmap--vision) · [Contributing](CONTRIBUTING.md)

</div>

---

<table>
<tr>
<td width="190" align="center">
  <img src="assets/brand/span-mascot.gif" alt="Span Cyber-Otter Mascot" width="165" />
  <br />
  <sub><em>Span — bridging local hosts &amp; AI agents</em></sub>
</td>
<td>

### Why Span?

AI clients, chatbots, and MCP consumers live in the cloud or remote sessions—while your codebases, terminals, databases, and local tools live on **your own hardware**.

**Span** removes the networking, OAuth, runtime, and process-supervision friction without forcing Docker, browser-based Electron shells, or third-party relays. It respects your existing environment (`supergateway`, Node/Bun, WSL2, or native runtimes) and exposes only what you explicitly configure. The core runs headless over SSH; `span ui` is presentation only over the same shared core.

</td>
</tr>
</table>

---

## Features

- **CLI-first, headless core:** the `span` binary works over SSH and on machines with no display server. Every lifecycle operation is a command: `doctor`, `status`, `info`, `start`, `stop`, `restart`, `logs` (see [CLI](#cli)).
- **Machine-readable output:** global `--json` emits a JSON envelope (`schema_version: 1`) instead of human text, e.g. `span --json status`, `span --json doctor`.
- **Honest diagnostics:** `span doctor` runs readiness checks (JS runtime, `supergateway`, `cloudflared`, `servers.json`, loopback ports) and prints remediation hints; warnings never masquerade as errors.
- **Built-in OAuth 2.1 proxy:** RFC 9728 protected-resource metadata, RFC 8414 authorization-server metadata, and RFC 7591 Dynamic Client Registration (DCR), with PKCE (`S256`) and passcode authorization. See [OAuth & token lifetimes](#oauth--token-lifetimes).
- **Persistent client linking:** access tokens live 24h; refresh tokens slide (30 days, extended on use, same token string — no rotation) but are clamped to a 180-day absolute cap from issuance. `span doctor` reports aggregate refresh-token lifetimes.
- **One supervised stack:** supergateway + OAuth proxy + Cloudflare quick tunnel, supervised as one process tree (cleaned up by descendant tree on stop).
- **Optional desktop UI:** `span ui` launches the Span Desktop control center ([`DEEIX-AI/cpui`](https://github.com/DEEIX-AI/cpui)); it is one command and one cargo feature (`gui`) among the headless core, never a separate lifecycle implementation.

---

## Architecture

```mermaid
flowchart LR
    D["Your MCP servers & tools<br/>(local commands, upstreams)"] --> SG["Supergateway<br/>127.0.0.1:8000"]
    SG --> OA["Built-in OAuth 2.1 Proxy<br/>PKCE S256 + DCR<br/>127.0.0.1:8002"]
    OA --> TUN["Cloudflare Quick Tunnel<br/>cloudflared tunnel --url http://127.0.0.1:8002<br/>(trycloudflare.com URL)"]
    TUN --> AI["AI / MCP Clients<br/>(ChatGPT · Gemini · Claude · Custom)"]
```

Span supervises supergateway on `127.0.0.1:8000`, proxies it through the built-in OAuth proxy on `127.0.0.1:8002`, and exposes only the OAuth proxy through a Cloudflare **quick tunnel**. The tunnel URL is extracted from `cloudflared` output and is new on every start — always read the current one from `span status` (for a stable URL that survives restarts, configure a named tunnel via `tunnel_token_file` — see [Connecting a Client](#connecting-a-client)).

---

## CLI

Source of truth: `span --help` (verified against `src/cli/mod.rs` at HEAD).

```text
Usage: span [OPTIONS] [COMMAND]

Commands:
  version  Print version and build provenance
  info     Show host environment, configuration paths and detected tools
  status   Show supervisor and service state
  doctor   Run readiness checks and print remediation hints
  start    Start the MCP stack in the background
  stop     Stop the running MCP stack
  restart  Restart the MCP stack
  logs     Print or follow the supervisor log
  ui       Launch the desktop control center (the default when no command is given)
```

Global options (accepted by every command):

| Option | Meaning |
| --- | --- |
| `--config <PATH>` | Path to `config.toml` (defaults to the platform configuration directory) |
| `--servers <PATH>` | Path to `servers.json` (MCP server definitions) for this invocation |
| `--json` | Emit a machine-readable JSON envelope instead of human-readable text |

Command options:

| Command | Options |
| --- | --- |
| `span start` | `--foreground` — stay in the foreground and stream the supervisor to this terminal |
| `span stop` | `--force` — kill the supervisor and its children if it does not stop gracefully |
| `span restart` | `--force` — kill the current supervisor if it does not stop gracefully |
| `span logs` | `-n, --lines <N>` (default `50`), `-f, --follow` — keep printing new lines (Ctrl+C to exit) |
| `span ui` | `--minimized` — start minimized to the notification area |

Running `span` with no command launches the desktop UI in a GUI build. In a headless (`--no-default-features`) build, `span ui` prints an honest error naming the disabled `gui` feature instead of failing silently.

Exit codes are part of the contract: `0` success, `1` runtime failure (stack did not start, `span doctor` found errors, …), `2` usage or configuration error.

---

## Quick Start

### Prerequisites on the selected target

> Easiest path: `span setup --install-missing` downloads pinned, verified copies of everything below into Span's own folder — no package manager needed. The manual prerequisites follow for those who prefer their own installs (system installs are detected and respected first):

- [`supergateway`](https://github.com/supercorp-ai/supergateway) in `PATH`, plus Node.js (`>= 20`) or Bun in `PATH` (`supergateway` runs on a JS runtime)
- [`cloudflared`](https://developers.cloudflare.com/cloudflare-one/connections/connect-apps/install-and-setup/installation/) in `PATH`
- A `servers.json` config — see [Configuration](#configuration). `span config init` writes a default `config.toml` plus a starter `servers.json` (demo folder only, never overwrites); the GUI's **Create Starter** button does the same for `servers.json`.

> **WSL2 note:** detection distinguishes WSL networking modes (`NAT` vs `mirrored`). With `networkingMode=mirrored` in `%USERPROFILE%\.wslconfig`, WSL `cloudflared` can reach the Windows OAuth proxy at `127.0.0.1`; on default NAT mode, install `cloudflared` on Windows too and Span falls back to the Windows `cloudflared`.

### Build and run (headless first)

```bash
git clone https://github.com/sandikodev/span.git
cd span

# Headless CLI-only binary (default features off — no X11/Wayland/dbus needed)
cargo build --release --no-default-features
# or, if just is installed:
just headless

./target/release/span doctor          # readiness checks + remediation hints
./target/release/span start           # start the stack in the background
./target/release/span status          # supervisor/services + current tunnel URL
./target/release/span logs --follow   # tail the supervisor log (Ctrl+C exits)
./target/release/span stop            # stop the stack
```

To also get the desktop UI, build with default features (`cargo build --release`); then `span ui` (or bare `span`) opens Span Desktop.

> **No C toolchain on this host?** Some development hosts have no `cc`/GUI headers. Run the pinned verification container instead — same matrix as CI:
>
> ```bash
> ./scripts/verify.sh headless   # cargo build --release --no-default-features in-container
> ./scripts/verify.sh all        # fmt + clippy + test + builds, in CI order
> ```

### Developer workflow (`just`)

```bash
just --list     # view all recipes
just run        # cargo run -- <args> (desktop app once; pass CLI args through)
just dev        # live-reload Linux/macOS/WSLg GUI (scripts/dev-linux-wslg.sh)
just dev-win    # cross-build & relaunch Windows .exe from WSL (scripts/dev-win-from-wsl.sh)
just lint       # cargo fmt --check + cargo clippy --all-targets -- -D warnings
just test       # cargo test
just check      # lint + test (+ cargo xwin clippy when cargo-xwin is installed)
just headless   # cargo build --release --no-default-features
just verify     # ./scripts/verify.sh all (pinned container matrix)
just release    # build portable release binaries in dist/ (scripts/build-release.sh)
```

---

## Configuration

Settings and runtime state live in the OS configuration directory under `span/`:

| Platform | Config directory |
| --- | --- |
| Linux / WSL | `$XDG_CONFIG_HOME/span/` (fallback `~/.config/span/`) |
| Windows | `%APPDATA%\span\` |
| macOS | `~/Library/Application Support/span/` |

| File | Purpose |
| --- | --- |
| `config.toml` | Span settings. Optional: a missing file means built-in defaults (supergateway `:8000`, OAuth `:8002`, servers at the default `servers.json` path below). Override per invocation with `--config <PATH>`. |
| `servers.json` | MCP server definitions consumed by supergateway. Default: `~/.config/span/servers.json` on Linux. Override per invocation with `--servers <PATH>`. |
| `.oauth-passcode` | Built-in OAuth passcode (0600). Generated on first run if missing/blank. |
| `oauth-state.json` | Persisted OAuth clients/tokens (0600). |
| `.internal-api-key` | Persisted internal API key shared with supergateway/proxy (0600; survives restarts). |
| `state/`, `logs/` | Supervisor state-file IPC (`state/`); stack logs (`logs/`, read by `span logs`). |

Starter `servers.json` shape (the shape the GUI's **Create Starter servers.json** writes; adjust the filesystem entry — or replace it with your own servers — before `span start`):

```json
{
  "port": 8000,
  "host": "127.0.0.1",
  "outputTransport": "streamableHttp",
  "stateful": true,
  "healthEndpoint": ["/healthz"],
  "mcpServers": {
    "filesystem": {
      "path": "/",
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"]
    }
  }
}
```

With this starter, the MCP endpoint route is `/mcp` (see below).

---

### First run on a clean machine

No Node, Bun, supergateway or cloudflared handy? `span setup` detects
what is already installed (system, user-local, or Span-managed), and

```bash
span setup --install-missing   # pinned, integrity-checked downloads (supergateway deps recorded, not pinned)
span doctor                    # verify everything is green
span start
```

downloads missing components into Span's managed runtime dir — no
package manager or administrator rights required. For a stable tunnel
URL that survives restarts, create a tunnel in the Cloudflare ZeroTrust
dashboard, save its token to a `0600` file, and set
`tunnel_token_file` (plus optional `tunnel_hostname`) in
`config.toml`; `span tunnel login` opens the browser auth flow. The
default quick tunnel needs no Cloudflare account at all — its URL is
new on every start.

## Connecting a Client

Works the same for Gemini's Custom MCP app and other custom MCP clients:

1. Start the stack and read the **current** tunnel URL (it changes on every quick-tunnel start):

   ```bash
   span start
   span status        # Tunnel: https://<random>.trycloudflare.com
   ```

2. In the client, add a custom MCP server with URL `https://<tunnel>/mcp`.
3. Leave the Client ID / Client secret fields **blank** so the client registers itself via Dynamic Client Registration (`POST /oauth/register`, RFC 7591). *Fallback:* register manually — `POST https://<tunnel>/oauth/register` with your client's `redirect_uris` (and `grant_types: ["authorization_code", "refresh_token"]`, `response_types: ["code"]`) returns a `client_id`/`client_secret` to paste into the form.
4. The browser opens Span's authorize page (`https://<tunnel>/oauth/authorize`). Enter the passcode from your machine and approve:

   ```bash
   cat ~/.config/span/.oauth-passcode   # Linux default config dir; see Configuration table
   ```

Client gating (account type, region, feature flags) is the client's business, not Span's — if a "custom app" menu is missing, that is the client provider, not the server.

---

## OAuth & Token Lifetimes

The built-in OAuth 2.1 proxy (default mode) implements PKCE with `S256`, RFC 9728 / RFC 8414 discovery, and RFC 7591 DCR; authorization codes are single-use and short-lived. An external OAuth command and a disabled mode are also configurable in `config.toml` (`oauth_mode`).

- **Passcode:** stored at `<config-dir>/.oauth-passcode` (e.g. `~/.config/span/.oauth-passcode`), created with `0600` permissions on first run; a hand-written passcode must be at least 8 characters. Regenerating it revokes all active tokens.
- **Access tokens:** 24 hours.
- **Refresh tokens:** 30-day sliding window — each successful refresh extends the stored expiry to `now + 30d` (same refresh-token string, no rotation), **clamped to a 180-day absolute cap** from issuance (`6 × 30d`). Past the cap, the refresh is rejected (`invalid_grant`, "refresh token exceeded maximum lifetime; re-authorize"), the record is removed, and the client must re-authorize with the passcode. Legacy persisted tokens without an issue timestamp derive their effective issue time as `expires_at − 30d`, so they keep their remaining window instead of dying at upgrade.
- **`span doctor` signaling:** when refresh tokens exist (and OAuth is not disabled), doctor adds a **"Refresh-token lifetimes"** item with aggregate counts only (total, legacy count, days to the nearest maximum-lifetime deadline). It is a warning when legacy tokens exist or the nearest deadline is under 30 days away; the remediation is to re-authorize before the deadline (regenerate the passcode if a leak is suspected).

---

## Desktop Control Center (`span ui`)

<div align="center">
  <img src="assets/screenshots/overview.png" alt="Span Desktop Overview" width="460" />
</div>

Built with [`DEEIX-AI/cpui`](https://github.com/DEEIX-AI/cpui) (native CPU rendering), the desktop control center is a presentation layer over the same core the CLI drives — it never implements lifecycle logic of its own:

- **Tabbed Workspace (`Overview`, `Setup`, `Preflight`, `Logs`):** daily operations in one viewport.
- **Native & WSL2 target awareness:** detects native Linux/macOS/Windows runtimes and WSL2 distributions (NAT vs mirrored networking, Windows `cloudflared` fallback).
- **The same preflight `span doctor` runs**, plus GUI conveniences such as the **Create Starter servers.json** button.

On Windows, `span ui` launches the sibling `span-gui` binary so no console window appears; on Unix it runs in-process. Headless builds omit the GUI entirely (see [CLI](#cli)).

---

## Roadmap & Vision

Span is now CLI-first: `span status --json`, `span doctor`, `span info`, and supervised `start/stop/restart/logs` ship in the headless core, with `span ui` as an optional presentation layer. The fuller vision — named profiles, OS credential stores, explicit per-operation capability permissions, and modular connectivity providers — is **roadmap, not shipped**: today there are no named profiles, no OS keychain integration (runtime secrets are `0600` files under the config directory), named tunnels via token file are shipped (quick tunnel remains the zero-config default).

- Read the full product vision, engineering principles, and verified gap analysis in:
  **[docs/brainstorming/2026-12-12-span-vision-and-handoff.md](docs/brainstorming/2026-12-12-span-vision-and-handoff.md)**
- Development runs a closed loop (reward-recorded episodes, frozen tests, deterministic gates): **[.agents/loop/program.md](.agents/loop/program.md)** and **[.agents/loop/rl_lessons.jsonl](.agents/loop/rl_lessons.jsonl)**.

---

## Community, Security & License

- [CONTRIBUTING.md](CONTRIBUTING.md) — Development setup, architecture map, and PR checklist
- [SECURITY.md](SECURITY.md) — Security guarantees & vulnerability disclosure policy
- [CHANGELOG.md](CHANGELOG.md) — Release history
- Licensed under the [MIT License](LICENSE)
