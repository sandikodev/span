<div align="center">

<img src="assets/brand/span-hero.gif" alt="Span — Animated Bridge Banner" width="760" />

<br />

<img src="assets/brand/span-logo.png" alt="Span Logo" width="84" />

# Span

**Your devices. Your agents. Your infrastructure. Your control.**

*Span installs, supervises, and exposes [supergateway](https://github.com/supercorp-ai/supergateway) + a tunnel provider — nothing wrapped around supergateway itself. Supergateway runs natively and the tunnel points straight at its port. CLI-first and headless-capable; the desktop control center is an optional GUI over the same core.*

[![CI](https://github.com/sandikodev/span/actions/workflows/ci.yml/badge.svg)](https://github.com/sandikodev/span/actions/workflows/ci.yml)
[![Release](https://github.com/sandikodev/span/actions/workflows/release.yml/badge.svg)](https://github.com/sandikodev/span/actions/workflows/release.yml)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-CPUI%20Native-0ea5e9)](https://github.com/DEEIX-AI/cpui)
[![License: MIT](https://img.shields.io/badge/License-MIT-22c55e.svg)](LICENSE)

[Quick Start](#quick-start) · [CLI](#cli) · [Architecture](#architecture) · [Configuration](#configuration) · [Connecting a Client](#connecting-a-client) · [Bundled Runtimes](#bundled-runtimes) · [Roadmap & Vision](#roadmap--vision) · [Contributing](CONTRIBUTING.md)

</div>

---

### Why Span?

Your MCP servers and tools live on **your own hardware**; cloud AI clients (ChatGPT, Gemini, Claude) live in the cloud. Span bridges them with the smallest possible moving parts: it detects or bundles the runtimes, supervises supergateway and one tunnel provider as a single stack, and gets out of the way. It runs **natively on each OS** (Windows, macOS, Linux — including a Linux binary inside WSL2, which is just Linux), respects your existing system installs, and never hides what it is doing: `span doctor` and `span status` tell you exactly what was found and what is reachable.

## Features

- **Installer + supervisor, nothing in between:** Span detects supergateway, a JS runtime (Node/Bun), and a tunnel binary; supervises supergateway + tunnel as one process tree; `start`/`stop`/`restart`/`status`/`logs` work identically from CLI and GUI.
- **Bundled release archives:** the Linux tarball and Windows zip ship pinned Node, supergateway, and cloudflared in `./runtimes/` next to the binaries. No downloads at runtime, no package manager, no admin rights. System installs always win over bundled ones when present.
- **Tunnel providers:** `cloudflared` quick tunnel by default (zero config), or a named tunnel via token file for a stable URL. The provider is a trait (`src/supervisor/tunnel/`) so future providers (Tailscale Funnel, ngrok, …) slot in without touching the core.
- **CLI-first, headless core:** every lifecycle operation is a command, with a global `--json` machine-readable envelope (`schema_version: 1`).
- **Honest diagnostics:** `span doctor` reports what it found (bundled/system/managed/legacy), what's reachable, and — when no supergateway API key is configured — plainly warns that the public tunnel URL is unauthenticated.
- **Optional desktop UI:** `span ui` (and bare `span` on a machine with a display) launches a thin CPUI control window over the same core: service lights, start/stop, public URL, configured MCP servers, log tail. On headless machines bare `span` explains itself and points at the CLI.

## Architecture

```
cloud client ──https──▶ tunnel provider ──http──▶ supergateway (127.0.0.1:<port>)
                                                        │ spawns
                                                        ▼
                                              your MCP servers (servers.json)
```

Span supervises exactly two processes: **supergateway** (native, `--config servers.json --host 127.0.0.1 --port <n>` plus any `supergateway_extra_args` you configure) and **one tunnel provider** (today: `cloudflared`, quick or named). There is no proxy, gateway-of-gateway, or auth layer owned by Span. A supervisor process per `start` owns the process tree; CLI and GUI only ever talk to it through the shared core + state file.

## CLI

```
span setup            report runtime detection (bundled / system / legacy managed)
span config init      write default config.toml + starter servers.json (never overwrites)
span doctor           readiness checks with remediation hints
span status           is it running? which URL? (--json for scripts)
span info             versions, paths, targets, tools
span start            start supergateway + tunnel (prints the public URL)
span stop             stop the stack (--force for a stuck supervisor)
span restart          stop + start
span logs [-n N] [-f] supervisor / supergateway / tunnel logs
span tunnel login     Cloudflare browser sign-in (named tunnels)
span ui               desktop control window (default with no command, needs a display)
span version          version + embedded commit
```

Global flags: `--config <path>` (config.toml), `--servers <path>` (servers.json, where supported), `--json`.

## Quick Start

1. **Get Span.** Download a bundled archive for your OS from [Releases](https://github.com/sandikodev/span/releases): Linux tarball or Windows zip (both ship pinned runtimes in `./runtimes/`). The Windows `.msi` installs the same bundled runtimes under `Program Files\Span\runtimes` (detected beside `bin\`); the Debian `.deb` contains only the Span binaries and expects system components (Node ≥ 20 or Bun, supergateway, cloudflared) on `PATH`.
2. **Create config:** `span config init` writes `config.toml` and a starter `servers.json` (one demo filesystem server — edit it to expose the MCP servers you actually want, e.g. your `codebase-memory-mcp` or any stdio MCP server supergateway can spawn).
3. **Check:** `span doctor` — every required component should be `found` (source `bundled` is fine).
4. **Run:** `span start`. It prints the public tunnel URL.
5. **Connect your client** to `<tunnel-url>/mcp` (see [Connecting a Client](#connecting-a-client)).

Members of the stack can be started individually from the GUI; lifecycle always goes through the supervisor, so CLI and GUI never disagree.

## Configuration

`config.toml` (defaults shown; legacy keys from older versions are ignored):

```toml
supergateway_port = 8000
tunnel_provider = "cloudflared"
supergateway_extra_args = []      # e.g. ["--apiKeyFile", "/path/to/keys.txt"]
extra_tunnel_args = []
# tunnel_token_file = "/path/to/token"   # set → named tunnel mode
# tunnel_hostname = "mcp.example.com"    # display only
```

`servers.json` is the standard supergateway config: an `mcpServers` object whose entries supergateway spawns (stdio commands) or proxies, exposed over streamable HTTP. Span generates a starter on `span config init` and validates it in `span doctor` (`supergateway --checkConfig`).

### First run on a clean machine

No installer wizard — by design there is nothing to download: bundled archives carry their runtimes. `span setup` shows exactly where each component was found (`bundled`, `system`, or legacy `managed` dirs from older Span versions). If something is missing, install it with your usual tooling (Node ≥ 20 or Bun; `npm install -g supergateway@4.4.0`; cloudflared from Cloudflare's releases) and re-run `span doctor`.

## Connecting a Client

Point your MCP client at `https://<tunnel-host>/mcp`. What authentication that URL expects depends entirely on how *you* configured the pieces — Span adds none of its own:

| Client auth mode | Works today? | Notes |
|---|---|---|
| **No authentication** (e.g. ChatGPT Developer Mode connector) | ✅ | Client connects straight to the tunnel URL, which forwards to supergateway. Anyone who learns the URL can use your MCP servers — treat quick-tunnel URLs like passwords, and prefer a named tunnel + key for anything sensitive. |
| **API key header** (`Authorization: Bearer …` / `X-API-Key`) | ✅ | Configure supergateway's native gate yourself: put `--apiKeyFile <path>` (one key per line, `0600`) in `supergateway_extra_args`. `span doctor`/`status` then report "API key configured". |
| **OAuth 2.1 required** (e.g. Gemini's connector) | ❌ (not in Span core) | Supergateway upstream has no OAuth2 authorization server (`--apiKey` is its only native gate), and Span deliberately does not wrap it in one. Options today: a tunnel-provider access policy in front of a named tunnel, or wait for provider-level auth. This is a known, documented limitation — not a silent failure. |

**Stable URL (named tunnel):** create a tunnel in the Cloudflare ZeroTrust dashboard, save its token to a `0600` file, set `tunnel_token_file` (and optionally `tunnel_hostname`) in `config.toml`, and route the hostname to the **supergateway port** (`127.0.0.1:8000`). `span doctor` checks the token file exists. Migrating from pre-simplify Span: named tunnels used to point at the Span OAuth port `8002` — repoint the route to `8000` once.

## Bundled Runtimes

Release archives pin exact component versions in **`runtimes.json`** (repo root) — the single source of truth packaging and CI read. The layout beside the executable is part of the contract and must match the detector in `src/platform/runtime.rs`:

```
runtimes/
  bin/cloudflared[.exe]
  supergateway/                 # npm global prefix (bin/supergateway[.cmd] + node_modules/)
  node-v<version>-<plat>/       # bin/node (node.exe on Windows)
```

| Component | Pinned version | Integrity at packaging time |
|---|---|---|
| Node.js | `runtimes.json: node_version` (22.21.0) | sha256 from nodejs.org `SHASUMS256.txt`, verified |
| supergateway | `supergateway_version` (4.4.0) | sha512 of the npm tarball, pinned in `runtimes.json`, verified |
| cloudflared | `cloudflared_version` (2026.12.0) | version-pinned release URL over TLS |

To bump a pin: edit `runtimes.json` and the matching `*_VERSION` consts in `src/platform/runtime.rs`, then rebuild packages (`./scripts/verify.sh package` locally; CI on release). Span itself never downloads at runtime.

## Developer Workflow

```bash
just check        # fmt + clippy + test (host toolchain)
just headless     # cargo build --release --no-default-features
./scripts/loop-gate.sh       # fast deterministic gate (container)
./scripts/verify.sh package  # build dist/ artifacts incl. bundled runtimes
```

Layout: `src/cli/` commands · `src/supervisor/` stack + tunnel providers · `src/platform/` detection · `src/servers.rs` servers.json · `src/config.rs` config.toml · `src/app.rs` GUI (presentation only).

## Upgrading from pre-simplify Span

- The built-in OAuth proxy, passcode, internal API key, WSL target, `span uninstall`, and `span setup --install-missing` are gone. Supergateway is exposed natively through the tunnel (see the auth matrix above).
- Old `config.toml` keys (`oauth_mode`, `oauth_port`, …) are ignored; everything else keeps working. A `target = wsl` preference is treated as native.
- `oauth-state.json`, `.oauth-passcode`, and `.internal-api-key` in the config dir are orphaned leftovers — safe to delete.
- Named tunnels: repoint your Cloudflare route from port `8002` to the supergateway port (`8000` default) once.
- **Uninstall (manual):** `span stop`, then delete the extracted archive folder (portable) or uninstall the `.deb`/`.msi`, and remove `~/.config/span` (Linux/macOS) or `%APPDATA%\span` (Windows) if you want your config/state gone too. Span-managed runtime dirs from older versions live under your local data dir (`span/runtimes/`) and can be deleted with it.

## Roadmap & Vision

- More tunnel providers behind the existing trait (Tailscale Funnel, ngrok, bore, frp, SSH reverse tunnels) — each is one submodule plus detector registration.
- Provider-side access policies for the named-tunnel path (the honest route to OAuth-grade protection for clients that require it, without wrapping supergateway).
- `.deb` bundling (today the `.deb` is binaries-only; zip/tarball/MSI bundle the pinned runtimes).

## Community, Security & License

See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md). MIT licensed — see [LICENSE](LICENSE).
