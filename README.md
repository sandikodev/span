<div align="center">

<img src="assets/brand/span-hero.gif" alt="Span — Animated Bridge Banner" width="760" />

<br />

<img src="assets/brand/span-logo.png" alt="Span Logo" width="84" />

# Span

**Connect all your devices to ChatGPT, Gemini, Claude, and other cloud AI platforms — safely, natively, under your control.**

*Turn any laptop, desktop, server, or headless machine into a **Span Agent** reachable from the cloud AI you already use every day.*

[![Website & Docs](https://img.shields.io/badge/Docs-sandikodev.github.io%2Fspan-2563eb?logo=astro)](https://sandikodev.github.io/span/)
[![CI](https://github.com/sandikodev/span/actions/workflows/ci.yml/badge.svg)](https://github.com/sandikodev/span/actions/workflows/ci.yml)
[![Release](https://github.com/sandikodev/span/actions/workflows/release.yml/badge.svg)](https://github.com/sandikodev/span/actions/workflows/release.yml)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-orange?logo=rust)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/License-MIT-22c55e.svg)](LICENSE)

[Website & Docs](https://sandikodev.github.io/span/) · [Why Span Agent?](#the-idea-your-devices-as-span-agents) · [Quick Start](#quick-start) · [Guides](docs/guides/multi-device.md) · [Standalone CLI Branch](https://github.com/sandikodev/span/tree/standalone) · [Releases](https://github.com/sandikodev/span/releases)

</div>

---

## The Idea: Your Devices as "Span Agents"

Most AI coding and automation tools force you into a new chat app or lock your files into one machine. **Span flips that around:**

- **Keep your cloud AI web UI as the brain & long-term memory** — use `gemini.google.com`, `chatgpt.com`, `claude.ai`, `kimi.ai`, `deepseek.com`, `muse.ai`, or any MCP-compatible client you already love.
- **Turn each device you own into a "Span Agent"** — install Span on your work laptop (*"Span Laptop"*), lab/school PC (*"Span School PC"*), headless Linux server (*"Span Server"*), or home workstation.
- **One conversation, multiple machines** — connect each device's HTTPS `/mcp` tunnel endpoint in your AI client's Custom App / MCP settings. Because cloud platforms retain your project instructions and memory across chats, the AI knows which machine holds which workspace, tool, or GPU — and delegates accordingly.

```text
                     ┌───────────────────────────────────────────┐
                     │        Cloud AI WebUI (Your Brain)        │
                     │  Gemini · ChatGPT · Claude · Kimi · More  │
                     └───────┬───────────────────┬───────────────┘
                             │ HTTPS /mcp        │ HTTPS /mcp
               ┌─────────────▼──────┐      ┌─────▼──────────────┐
               │   "Span Laptop"    │      │   "Span Server"    │
               │   Tunnel + Native  │      │   Tunnel + Native  │
               │    supergateway    │      │    supergateway    │
               └─────────┬──────────┘      └─────────┬──────────┘
                         │ stdio                     │ stdio
                         ▼                           ▼
                  Local MCP Servers          Server MCP Servers
               (files, git, terminal)      (docker, GPU, logs, DB)
```

> **Curious what Span actually does under the hood?**  
> Span **does not** re-implement MCP or wrap `supergateway` in another protocol layer. It simply installs/bundles `Node + supergateway + cloudflared`, supervises both processes cleanly from one CLI + optional desktop UI, and gets out of the way. If you prefer running raw commands with zero Span binary, see the [**`standalone`**](https://github.com/sandikodev/span/tree/standalone) branch.

---

## Key Capabilities

- **Zero wrapper overhead:** `supergateway` runs natively and your tunnel points directly at `127.0.0.1:<port>/mcp` (Streamable HTTP).
- **Bundled release archives:** Windows `.msi` / `.zip` and Linux `.tar.gz` ship pinned `Node`, `supergateway`, and `cloudflared` in `./runtimes/` right beside `span`. No manual package-manager juggling required (and if you already have system tools on `PATH`, Span detects and uses them).
- **Multi-device ready:** Give each host its own tunnel hostname and `toolPrefix` (e.g. `laptop_`, `server_`, `lab_`) so multiple Span Agents never collide inside the same AI chat.
- **Honest diagnostics (`span doctor`):** Tells you immediately which runtimes were detected (`bundled` vs `system`), whether `servers.json` validates, and warns loudly when a public tunnel has no `--apiKeyFile` or provider access policy.
- **Headless CLI & optional Desktop UI:** Works identically over SSH/tmux (`span start`, `span status`, `span logs`, `--json`) and via a native [CPUI](https://github.com/DEEIX-AI/cpui) desktop window (`span ui`, previewed on the [interactive web showcase](https://sandikodev.github.io/span/#control-center)).

---

## Quick Start

1. **Install Span** from [**Releases**](https://github.com/sandikodev/span/releases) or [sandikodev.github.io/span](https://sandikodev.github.io/span/):
   - **Windows:** `span-<ver>-x86_64.msi` (installer) or `span-<ver>-windows-x86_64.zip` (portable with bundled runtimes)
   - **Linux:** `span-<ver>-linux-x86_64.tar.gz` (bundled runtimes) or `span_<ver>-1_amd64.deb` (uses system Node/Bun + `supergateway` + `cloudflared`)
   - **From source:** `cargo install --path . --locked`
2. **Initialize config:**
   ```bash
   span config init
   ```
   This creates `config.toml` and a starter `servers.json`. Edit `servers.json` to add the community MCP servers you want on this machine (see [Recommended MCP Servers](docs/guides/mcp-servers.md)).
3. **Verify readiness:**
   ```bash
   span doctor
   ```
4. **Start & get your public MCP endpoint:**
   ```bash
   span start
   ```
   Span prints `https://<tunnel-host>/mcp`. Paste that URL into your AI client's Custom App / MCP connector.

---

## Documentation & Guides

Browse the full web docs at **[sandikodev.github.io/span](https://sandikodev.github.io/span/)**, or jump directly into the source guides (always synced live to the site):

| Guide | What it covers |
| :--- | :--- |
| [**Getting Started**](docs/guides/getting-started.md) | Installing on Windows/Linux/macOS, bundled runtimes vs system installs, first run |
| [**Multi-Device Span Agents**](docs/guides/multi-device.md) | Naming *Span Laptop* / *Span Server* / *Span Lab*, `toolPrefix`, Named Tunnels, scoping permissions per machine |
| [**Connecting AI Clients**](docs/guides/connecting-clients.md) | Gemini, ChatGPT, Claude, Cursor, Claude Desktop, and authentication tradeoffs (`--apiKeyFile` vs Named Tunnel policies) |
| [**Recommended MCP Servers**](docs/guides/mcp-servers.md) | Mature community MCP servers (Filesystem, DesktopCommander, Playwright, Git/GitHub, Docker/DB) + `servers.json` recipes |
| [**CLI & Configuration Reference**](docs/guides/cli-and-config.md) | Every command, `--json` schema, `config.toml`, `servers.json`, and bundled `runtimes.json` pins |
| [**Site Maintenance & Auditing**](docs/guides/site-maintenance.md) | Build reversing, multi-viewport dynamic checks, Google Search Console sitemaps, and agentic SEO workflow |
| [**`standalone` Branch**](https://github.com/sandikodev/span/tree/standalone) | Educational reference showing the bare 2-command terminal setup (`npx supergateway` + `cloudflared`) without Span |

---

## CLI Overview

```text
span setup            detect Node/Bun, supergateway, cloudflared (bundled vs system)
span config init      create starter config.toml + servers.json (never overwrites)
span doctor           run readiness checks and security warnings
span start            start supergateway + tunnel in background and print public URL
span status           show running services, PIDs, auth status, and tunnel URL
span logs [-n N] [-f] view supervisor, supergateway, and tunnel logs
span restart / stop   cleanly restart or terminate the stack
span tunnel login     authenticate cloudflared for persistent named tunnels
span ui               open the native desktop control window
```

---

## Architecture & Security Model

Span supervises **two processes**: `supergateway --config servers.json --host 127.0.0.1 --port <port>` and one tunnel provider (currently `cloudflared`, quick or named). It adds **no wrapper or hidden auth proxy** around `supergateway`:

- **API key protection:** Pass `["--apiKeyFile", "/path/to/keys.txt"]` in `supergateway_extra_args` inside `config.toml` (`chmod 0600`) to require `Authorization: Bearer <key>` / `X-API-Key`.
- **OAuth / SSO-grade protection:** Pair a Cloudflare Named Tunnel (`tunnel_token_file`) with Cloudflare Access or an external OIDC IdP using `supergateway`'s native `jwt` configuration in `servers.json`.

See [ARCHITECTURE ADR](docs/adr/0001-native-gateway.md) and [SECURITY.md](SECURITY.md) for details.

---

## Roadmap & Contributing

- **Additional tunnel providers:** Tailscale Funnel, ngrok, bore, frp, and SSH reverse tunnels behind `src/supervisor/tunnel/`.
- **`.deb` / Homebrew / WinGet distribution** alongside standalone tarballs & MSI installers.
- See [CHANGELOG.md](CHANGELOG.md), [CONTRIBUTING.md](CONTRIBUTING.md), and [LICENSE](LICENSE) (MIT).
