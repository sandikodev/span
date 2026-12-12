<div align="center">

<img src="assets/brand/span-hero.gif" alt="Span — Animated Bridge Banner" width="760" />

<br />

<img src="assets/brand/span-logo.png" alt="Span Logo" width="84" />

# Span

**Your devices. Your agents. Your infrastructure. Your control.**

*A lightweight, local-first native Rust bridge & desktop control center connecting your computing environments, MCP servers, and AI workflows—without surrendering control of your machine.*

[![CI](https://github.com/sandikodev/span/actions/workflows/ci.yml/badge.svg)](https://github.com/sandikodev/span/actions/workflows/ci.yml)
[![Release](https://github.com/sandikodev/span/actions/workflows/release.yml/badge.svg)](https://github.com/sandikodev/span/actions/workflows/release.yml)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-CPUI%20Native-0ea5e9)](https://github.com/DEEIX-AI/cpui)
[![License: MIT](https://img.shields.io/badge/License-MIT-22c55e.svg)](LICENSE)

[Features](#features) · [Architecture](#architecture) · [Quick Start](#quick-start) · [Roadmap & Vision](#roadmap--vision) · [Contributing](CONTRIBUTING.md)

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

**Span** removes the networking, OAuth, runtime, and process-supervision friction without forcing Docker, browser-based Electron shells, or third-party relays. It respects your existing environment (`supergateway`, Node/Bun, WSL2, or native runtimes) and exposes only what you explicitly configure.

</td>
</tr>
</table>

---

## Architecture

```mermaid
flowchart LR
    D["Your Device<br/>(Native OS / WSL2 / Local MCPs)"] --> SG["Supergateway<br/>127.0.0.1:8000"]
    SG --> OA["Built-in OAuth 2.1 Proxy<br/>PKCE S256 + DCR (:8002)"]
    OA --> TUN["Connectivity Layer<br/>(Cloudflare Tunnel · Local · LAN)"]
    TUN --> AI["AI / MCP Clients<br/>(ChatGPT · Gemini · Claude · Custom)"]
```

---

## Desktop Control Center (`Span Desktop`)

<div align="center">
  <img src="assets/screenshots/overview.png" alt="Span Desktop Overview" width="460" />
</div>

Built with [`DEEIX-AI/cpui`](https://github.com/DEEIX-AI/cpui) (GPU-free native CPU rendering, ~5–10 MB portable binaries):

- **Tabbed Workspace (`Overview`, `Setup`, `Preflight`, `Logs`):** Fits daily operations cleanly into one viewport without clutter.
- **Native & WSL2 Target Awareness:** Detects local Linux/macOS/Windows runtimes and WSL2 distributions (checking `NAT` vs `mirrored` networking and Windows `cloudflared` fallback), hiding redundant selectors when only one runtime exists.
- **Honest Preflight Readiness Checks:** Verifies `bun`/`node`, `supergateway --checkConfig`, `cloudflared`, loopback ports, and upstream local endpoints before launching.
- **Embedded OAuth 2.1 + PKCE (`S256`) Proxy:** Implements RFC 9728, RFC 8414, and RFC 7591 Dynamic Client Registration in Rust (with passcode rotation & token revocation) or delegates to an external OAuth command via `SUPERGATEWAY_*` environment variables.
- **Process-Tree Supervision & Live Logs:** Cleans up full descendant trees (`JobObject` on Windows, `setsid`/PGID on Unix, `SG_TRAY_RUN_ID` on WSL), keeps `stdin` piped cleanly, formats local-time timestamps, and classifies `Info`/`Warn`/`Error` severity accurately.

---

## Prerequisites on the Selected Target

- [`supergateway`](https://github.com/supercorp-ai/supergateway) in `PATH` + Node.js (`>= 20`) or Bun
- [`cloudflared`](https://developers.cloudflare.com/cloudflare-one/connections/connect-apps/install-and-setup/installation/) in `PATH`
- A `servers.json` config (or click **Create Starter servers.json** inside Span)

> **WSL2 Note:** When supervising WSL from the Windows binary, setting `networkingMode=mirrored` in `%USERPROFILE%\.wslconfig` lets WSL `cloudflared` reach the Windows OAuth proxy at `127.0.0.1`. On default NAT mode, install `cloudflared` on Windows as well so Span automatically falls back to Windows `cloudflared`.

---

## Quick Start

```bash
# Clone the repository
git clone https://github.com/sandikodev/span.git
cd span

# Run once
cargo run
# or with just
just run
```

### Developer Workflow (`just` + `watchexec`)

```bash
just --list     # View all tasks
just dev        # Event-driven auto-rebuild & restart (Linux / macOS / WSLg)
just dev-win    # Cross-build & relaunch Windows .exe from WSL (via cargo-xwin)
just lint       # cargo fmt --check + cargo clippy --all-targets -- -D warnings
just test       # Run all offline unit & integration tests
just check      # lint + test + cargo xwin check
just release    # Build portable Linux & Windows executables in dist/
```

> **WSLg Note (X11 fallback):** If WSLg's Wayland compositor (`weston`) encounters intermittent CSD subsurface issues on your machine, install `libxkbcommon-x11-dev` and run `env -u WAYLAND_DISPLAY cargo run` to use XWayland.

---

## Configuration

Settings persist to your standard OS configuration directory:

| Platform | Path |
| --- | --- |
| Linux / WSL | `$XDG_CONFIG_HOME/span/config.toml` (fallback `~/.config/span/config.toml`) |
| Windows | `%APPDATA%\span\config.toml` |
| macOS | `~/Library/Application Support/span/config.toml` |

---

## Roadmap & Vision

Span is evolving from its initial desktop control center into a full **CLI-first, local-first host connectivity layer** (`span status --json`, `span doctor`, named profiles, OS credential stores, explicit per-operation capability permissions, and modular connectivity providers).

- Read the full product vision, engineering principles, and verified gap analysis in:  
  **[docs/brainstorming/2026-12-12-span-vision-and-handoff.md](docs/brainstorming/2026-12-12-span-vision-and-handoff.md)**

---

## Community, Security & License

- [CONTRIBUTING.md](CONTRIBUTING.md) — Development setup, architecture map, and PR checklist
- [SECURITY.md](SECURITY.md) — Security guarantees & vulnerability disclosure policy
- [CHANGELOG.md](CHANGELOG.md) — Release history
- Licensed under the [MIT License](LICENSE)
