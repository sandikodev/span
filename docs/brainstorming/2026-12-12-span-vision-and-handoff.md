# Span — Brainstorming Record, Product Vision & Handoff Brief

**Date:** 2026-12-12  
**Origin Repository:** `supergateway-tray` (prototype & current foundation for **Span**)  
**Status:** Brainstorming & Vision Documented · Foundation Implemented & Tested (see Part II)

---

## Part I — How We Got Here (Session Context & Evolution)

This project started with a practical need: letting cloud AI clients (`chatgpt.com`, `gemini.google.com`, and other MCP-compatible clients) securely reach tools and environments on a personal Windows 11 + WSL2 Ubuntu workstation without manual terminal juggling.

What emerged across two stages of exploration:

1. **First working prototype (`supergateway-tray`):**  
   A portable Rust + [CPUI](https://github.com/DEEIX-AI/cpui) desktop app supervising a 3-service local stack (`supergateway`, an embedded Rust OAuth 2.1 + PKCE + Dynamic Client Registration reverse proxy, and `cloudflared` Quick Tunnel), with Native/WSL2 target detection, real preflight verification, process-tree cleanup, and a tabbed control window (`Overview`, `Setup`, `Preflight`, `Logs`).
2. **Realization during real-world use:**  
   - In environments like WSLg (or headless/minimal Linux desktops), the system tray isn't even available—the app runs purely in window mode. Calling the product *“Supergateway Tray”* conflated **one optional desktop feature** (`tray`) and **one underlying integration** (`supergateway`) with the product's actual identity.
   - The real value is broader and more durable: **an open-source, local-first, native Rust infrastructure bridge** connecting a user's devices, MCP servers, local runtimes, and AI workflows—CLI-first (usable headless without a GUI), respectful of existing user installations, security-bounded by explicit capabilities, and independent of any single gateway, tunnel provider, OS, or AI vendor.

That brainstorming converged on the product name **Span** and the master brief below, intended to guide incremental refactoring and evolution on the next development machine.

---

# SPAN — Master Product Vision, Engineering Context & Implementation Brief

You are an engineering agent working on **Span**, an open-source, cross-platform application built primarily with Rust and CPUI.

This document contains the product brainstorming, technical direction, architectural considerations, design philosophy, constraints, and implementation priorities established before and during the project planning discussion.

Your responsibility is to understand the complete context before making technical changes.

Do not treat every idea in this document as an instruction to implement immediately. Distinguish between:

1. Product vision.
2. Current implementation scope.
3. Architectural principles.
4. Optional future capabilities.
5. Explicit constraints and things that must not be built yet.

The immediate objective is to build a reliable, maintainable, genuinely usable open-source product.

---

## 1. Product Identity

### Name

**Span**

The product name is intentionally short, memorable, and independent of any particular underlying technology.

The name should remain appropriate as the project evolves.

Do not name the product after Supergateway. Supergateway is an integration and underlying component, not the identity of the product itself.

### Product naming conventions

- Product / application: `Span`
- Core executable / CLI: `span`
- Desktop application: `Span Desktop`
- Device-side agent: `Span Agent`

The initial application should simply be called **Span**.

The Desktop designation belongs to the desktop dashboard edition, not the core product name.

### Product positioning

**Your devices. Your agents. Your infrastructure. Your control.**

Span is a lightweight, native, cross-platform application that connects local computing resources, devices, MCP servers, and AI workflows.

It enables AI models, agents, and MCP clients to securely consume resources made available by the user's own devices.

Span is not another chatbot, LLM, or agent framework.

It is an infrastructure layer between the user's devices and the AI tools they choose to use.

The product should be useful to developers, technical users, self-hosters, and eventually ordinary users who want their AI tools to work with their own computing environments.

### Core philosophy

- Local-first.
- Privacy-conscious.
- User-controlled.
- Native execution.
- Cross-platform.
- Agent-compatible.
- Lightweight.
- Maintainable.
- Open-source friendly.
- Respectful of the user's existing environment.

---

## 2. Why Span Exists

Modern AI workflows increasingly involve agents, chatbots, LLMs, and MCP clients.

However, the resources that users want these agents to access frequently remain on their own devices:

- Source code and repositories.
- Local files and directories.
- Development environments.
- Databases.
- Local APIs.
- MCP servers.
- Docker resources.
- Home labs.
- NAS and storage.
- Local development workloads.
- Host operating-system capabilities.
- Other services running on the user's machines.

Users want AI agents to assist with their work without necessarily uploading all their data to third-party infrastructure.

At the same time, making local resources remotely accessible is often unnecessarily complicated.

Users encounter difficulties with:

- Network configuration.
- DNS.
- Tunnels.
- Authentication.
- Device pairing.
- Cross-network connectivity.
- Runtime management.
- Process supervision.
- MCP server configuration.
- Troubleshooting.
- Maintaining persistent connections.

Span aims to make this experience considerably simpler.

The user installs Span on a device, configures the resources they want to expose, and connects the device to compatible AI workflows.

The user should retain control over which resources are available and which operations are permitted.

---

## 3. The Relationship Between Span and Supergateway

Supergateway is an important part of the current project direction.

However, Span must not become merely a graphical wrapper for Supergateway.

Supergateway is one component within a broader host-resource connectivity application.

Span should be able to:

1. Detect an existing Supergateway installation.
2. Inspect its runtime and configuration.
3. Help users install a suitable runtime when necessary.
4. Start, stop, restart, and monitor managed gateway processes.
5. Integrate with existing gateway deployments.
6. Expose the resulting capabilities through appropriate connectivity mechanisms.
7. Present useful status and diagnostics.

The project must distinguish between:

**Existing user-managed installations**

- Respect existing installations.
- Do not overwrite or relocate them automatically.
- Detect their executable paths and versions.
- Avoid modifying existing configurations without consent.
- Support custom deployment configurations.

**Span-managed installations**

- Allow Span to manage an installation when requested.
- Prefer native upstream executables when available.
- Use a compatible native runtime when a standalone executable is unavailable.
- Track installation provenance.
- Make installation and updates explicit user actions.

Do not assume every Supergateway deployment is identical.

Some users may have custom configurations, including:

- Custom entrypoints.
- Bun or Node.js runtime configurations.
- OAuth proxies.
- WSL MCP bridges.
- Custom MCP servers.
- Existing authentication and networking arrangements.

Design integrations so these existing deployments can be accommodated without forcing users to abandon their current setup.

---

## 4. Rust and CPUI

### Rust

Span should be primarily implemented in Rust.

Rust is a deliberate technical choice, not merely a branding decision.

The intended advantages include:

- Native executable distribution.
- Efficient resource usage.
- Good process and operating-system integration.
- Strong type safety.
- Explicit error handling.
- Maintainable systems programming.
- Suitable foundations for long-running background processes.
- Cross-platform compilation and distribution.

Rust does not automatically guarantee security, performance, or correctness.

Those qualities must be achieved through engineering discipline, careful dependencies, testing, and sensible architecture.

Avoid introducing unnecessary abstraction layers or excessive crates.

Prefer understandable Rust code over complicated framework-driven architecture.

### CPUI

CPUI is the intended GUI technology: <https://github.com/DEEIX-AI/cpui>

The intended direction is to use a native Rust GUI rather than building the desktop application around a browser runtime.

The GUI should not own the business logic.

The GUI should be a presentation and interaction layer over shared Span functionality.

The same core operations must be available to the CLI and GUI.

Do not duplicate gateway management, host detection, configuration, or process-management logic inside GUI components.

Before implementation, inspect the current CPUI repository and documentation.

Do not assume experimental platform support is equivalent to verified production support.

---

## 5. Product Architecture and Responsibilities

Keep the architecture modest.

Initially, Span should be a straightforward Rust application with clearly separated modules.

Do not create a large multi-crate workspace or an elaborate orchestration framework without a demonstrated technical need.

The main responsibilities are:

### A. Host detection and inventory

Understand the actual environment where Span runs:

- Operating system and version.
- CPU architecture.
- Linux distribution.
- Package manager.
- Service manager.
- Runtime availability.
- Executable locations.
- Existing gateway installations.
- Relevant network capabilities.
- WSL versus native execution.
- Containerized versus native execution where detectable.

The application must distinguish between a native host, WSL environment, container, and other execution environments when relevant.

### B. Gateway management

Manage Supergateway and its associated runtime: detect, inspect, install when requested, configure, start, stop, restart, monitor, collect logs, and diagnose failures.

### C. Network and connectivity

Provide a consistent interface for managing supported connectivity integrations:

- Localhost.
- LAN.
- Cloudflare Tunnel (`cloudflared`).
- Tailscale.
- Headscale.
- Other compatible providers where justified.

Do not assume all these technologies perform the same function (for example, Cloudflare Tunnel vs Tailscale vs Headscale vs `wrangler`). Model integrations according to their actual capabilities; do not force them into an inaccurate universal tunnel abstraction.

### D. Configuration and profiles

Manage persistent configuration and user-defined profiles so users can maintain different configurations for different devices or use cases.

### E. Process management

Manage external processes safely: launch, track state, capture logs, handle termination, detect unexpected exits, avoid spawning duplicate managed processes, and recover useful state after restarts. Do not introduce a mandatory daemon solely for architectural elegance.

### F. Interfaces

Provide CLI, optional GUI, desktop dashboard, and optional tray integration—all reusing the same underlying core functionality.

---

## 6. Cross-Platform Requirements

Span must be designed as a native application. It must not require WSL, Docker, a VM, a mandatory Linux execution layer, or a browser-based runtime for the core application.

Target platforms:
- **Windows:** Windows process management, configuration directories, Windows Credential Manager, optional startup/service integration, desktop GUI, optional notification-area tray.
- **Linux:** Across distributions (Debian, Ubuntu, Fedora, RHEL, Arch, Void, Gentoo, Alpine, etc.), respecting package managers, libc, service managers (`systemd` is not universal), and filesystem conventions.
- **macOS:** Application conventions, `~/Library/Application Support/span`, process management, Keychain integration.
- **BSD:** Desirable portability consideration (never claim production support without testing on actual target OSes).
- **Mobile:** Future considerations only; do not compromise desktop/host-agent architecture prematurely.

---

## 7. Runtime and Package Manager Detection

Detect native package managers (`winget`, `Scoop`, `Chocolatey`, `Homebrew`, `MacPorts`, `apt`, `dnf`, `pacman`, `apk`, `xbps`, `emerge`, `pkg`, etc.) incrementally as small adapters, without:
- silently installing software,
- modifying global `PATH` or shell configuration without consent,
- replacing existing installations without explicit approval,
- forcing Docker or Node.js when a standalone executable suffices.

---

## 8. Configuration and State Management

Configuration must not depend on the GUI and must use OS-appropriate paths (`$XDG_CONFIG_HOME/span` / `~/.config/span`, `%APPDATA%\span`, `~/Library/Application Support/span`).

Illustrative structure:

```text
<config-dir>/span/
├── config.toml
├── profiles/
├── inventory/
├── state/
└── logs/
```

Keep distinguishable:
- **Host inventory** (what exists on the machine)
- **Desired configuration** (what the user wants Span to do)
- **Profiles** (named configurations per use case/device)
- **Runtime state** (PID, status, health, connectivity—never assume configured == running)

### Secrets

Never store credentials, tokens, or sensitive authentication material in plaintext TOML. Prefer OS credential stores (Windows Credential Manager, macOS Keychain, Linux Secret Service) with an explicit fallback strategy when unavailable, and never leak secrets into logs, CLI output, MCP responses, errors, or process arguments unnecessarily.

---

## 9. CLI-First Design

CLI is a first-class interface (usable on headless systems without a GUI). Illustrative commands (inspect existing repo before finalizing):

```text
span version
span info
span status [--json]
span doctor [--json]

span start
span stop
span restart

span logs [-f]

span profile list
span profile show
span profile use <name>

span runtime detect
span runtime install

span network status

span ui
```

Machine-readable `--json` output must be stable, structured, and independent of human-readable terminal formatting.

---

## 10. Background Processes, Desktop, and Tray

Keep separate: CLI operation, background process supervision, desktop application, tray (optional desktop convenience), and native OS service integration (`systemd`, `OpenRC`, `runit`, `s6`, `dinit`, `launchd`, Windows Services / Task Scheduler, BSD `rc.d`—implement only what is justified).

For Windows and WSL: support native Windows and native Linux/WSL as distinct execution environments without breaking existing user deployments, and never require WSL as the foundation for Span or a Windows companion for ordinary Linux installations.

---

## 11. Network Access and Connectivity Modes

Support Local, LAN, Private network (Tailscale / Headscale), and Public access (tunnel providers). Public exposure must never mean unauthenticated access by default. Respect existing user-managed tunnel installations.

---

## 12. Security and Permissions

Remote host management can become RCE if implemented carelessly. Span must not expose unrestricted shell execution through a public MCP/SSE endpoint by default.

Design around explicit capabilities (e.g., `host.read`, `host.inspect`, `gateway.read`, `gateway.start`, `gateway.stop`, `gateway.restart`, `runtime.install`, `network.manage`, `service.manage`, `shell.execute`), explicit authentication, device identity/pairing, per-operation permissions, revocation, audit logs, restricted defaults, and clear user consent.

---

## 13. MCP and AI-Agent Compatibility

Provide predictable input/output schemas, structured errors, stable status, clear permission boundaries, auditability, idempotency where appropriate, and vendor-agnostic support across MCP clients—while remaining useful even when no AI client is connected.

---

## 14. Desktop Dashboard Direction

Span Desktop is a shared-core interface (not the device-side agent). Future multi-device inventory/permissions/troubleshooting are longer-term directions; do not build a complicated multi-device cloud control plane prematurely.

---

## 15. Keep the Architecture Simple & 16. Design Principles

- Maintainability over cleverness; understandable Rust without excessive crates or premature plugin frameworks.
- Native behavior over forced uniformity.
- Existing environment first; explicit operations requiring consent.
- CLI and GUI parity; headless support.
- Reliable health/state reporting and actionable diagnostics.

---

## 17. Explicitly Out of Scope (Current Implementation)

Do not implement or design dependencies for:
- Commercial subscriptions, billing, accounts, or payments.
- Hosted commercial services, relay networks, or multi-tenant cloud control planes.
- A full web app / web admin dashboard.
- A complete mobile application.

---

## 18. Prioritized Implementation Sequence & 19. Agent Instructions

1. Audit the current repository first (`Cargo.toml`, modules, tests, gaps, platform limits).
2. Establish a reliable shared core (config, host inventory, runtime detection, gateway inspection, process lifecycle, status, diagnostics, logging).
3. Build native gateway and connectivity integrations incrementally.
4. Build CLI-first interface + `--json` parity.
5. Keep CPUI GUI strictly as a presentation layer over the shared core.
6. Harden desktop usability and verify release binaries on real target OSes before claiming production support.

---

## Part II — Verified Repository State & Gap Analysis (At Handoff: 2026-12-12)

This snapshot reflects what actually exists and was verified in this repository before transferring to the next laptop.

### 1. Current Repository Map

```text
supergateway-tray/
├── Cargo.toml                  # Edition 2024, MSRV 1.89, cpui + cpui-desktop + tokio/hyper/serde/toml
├── justfile                    # Developer tasks (run, dev, dev-win, fmt, lint, test, check, release)
├── rustfmt.toml                # edition = "2024", max_width = 100
├── CONTRIBUTING.md             # Contributor setup & PR checklist
├── LICENSE                     # MIT
├── .github/                    # CI (ubuntu-latest + windows-latest) & issue/PR templates
├── scripts/
│   ├── dev-linux-wslg.sh       # Live reload via watchexec (fallback polling loop if absent)
│   ├── dev-win-from-wsl.sh     # Cross-build & relaunch Windows .exe from WSL via watchexec/cargo-xwin
│   └── build-release.sh        # Portable Linux + Windows release builds
└── src/
    ├── main.rs                 # Minimal CLI (--minimized, --config), SingleInstance, cpui::run
    ├── lib.rs                  # Module exports + embedded icon
    ├── app.rs                  # Tabbed CPUI UI (Overview, Setup, Preflight, Logs), tray sync, async triggers
    ├── config.rs               # AppConfig (config.toml), JSONC servers.json parser, starter config
    ├── platform/
    │   ├── detect.rs           # Native/WSL2 distro + NAT/mirrored detection, OS file/URL opener
    │   └── preflight.rs        # Checks for bun/node, supergateway (--checkConfig), cloudflared, ports, upstreams
    ├── oauth/
    │   ├── store.rs            # OAuth passcode & token store (0600 file-based)
    │   └── proxy.rs            # Built-in RFC 9728 / 8414 / 7591 + PKCE S256 streaming reverse proxy
    └── supervisor/
        ├── process.rs          # ManagedProcess (JobObject, setsid/PGID, WSL run-ID, piped stdin keepalive)
        └── stack.rs            # 3-service orchestrator, local-time logs, log level classification
```

### 2. What Is Working & Verified Today

- `just check` passes cleanly (`cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` with **25/25** offline tests passing, and `cargo xwin check --target x86_64-pc-windows-msvc`).
- End-to-end live Quick Tunnel + Built-in OAuth 2.1 + Supergateway stack verified serving `/.well-known/oauth-authorization-server` (`HTTP/2 200` over `*.trycloudflare.com`).
- `ManagedProcess` keeps `stdin` open via `Stdio::piped()` (preventing `supergateway`'s `stdin closed. Exiting...` shutdown) and cleans up descendant process trees cleanly.

### 3. Concrete Gaps Between Current Code and Span Vision

| Area | Current State | Target Span Direction |
| --- | --- | --- |
| Identity & Naming | Named `supergateway-tray`, `APP_ID = "io.supergateway.tray"`, config dir `supergateway-tray` | Rename crate, binary (`span`), config dirs (`span`), and product framing |
| CLI Parity | Only `--minimized` and `--config` exist; `main.rs` always starts GUI | Full CLI subcommands (`status`, `doctor`, `start`, `stop`, `logs`, `profile`, `ui`) + `--json` |
| Headless Mode | GUI crate (`cpui`) is required by the binary entrypoint | Shared core cleanly usable without X11/Wayland/desktop environment |
| Host Inventory & Package Managers | Detects Native/WSL2, `bun`/`node`, `supergateway`, `cloudflared` | Broaden OS/distro/package-manager/service-manager inventory & runtime provenance |
| Profiles & Config Separation | Single `config.toml` + `servers.json` | Separate inventory, desired config, named profiles, and runtime state |
| Secrets Storage | `0600` files (`.oauth-passcode`, `.internal-api-key`) in config dir | OS Credential Manager / Keychain / Secret Service + explicit fallback |
| Capabilities & Security | OAuth gate + unauthenticated-tunnel opt-out switch | Explicit per-operation capabilities, pairing/revocation, audit logs |
| Connectivity Providers | `cloudflared` Quick Tunnel only (`extra_tunnel_args` for flags like `--protocol http2`) | Distinct models for Local, LAN, Tailscale/Headscale, Cloudflare Tunnel (incl. protocol option) |

### 4. Known Platform Caveat (WSLg)

- When running the Linux binary on WSLg (`weston 9.0.0` with `rdprail-shell`), `winit`'s Wayland CSD (`5` `wl_subsurface` frames) can intermittently trigger a `weston` `SIGSEGV` (`Io error: Broken pipe (os error 32)`). Running on XWayland (`env -u WAYLAND_DISPLAY cargo run` once `libxkbcommon-x11` `.so` is available) or native Linux/Windows avoids this compositor bug.

### 5. Immediate Start Instructions on the New Laptop

1. Install Rust (`1.89+`), [`just`](https://github.com/casey/just), and [`watchexec`](https://github.com/watchexec/watchexec) (optional: `cargo-xwin` for Windows cross-checks).
2. Clone or unpack this repository and verify baseline health:
   ```bash
   just check
   just run
   ```
3. Before making structural renames/changes, run the **Immediate Instruction** audit from Part I against the actual codebase (`Cargo.toml`, `src/` modules, `cpui` docs) and evaluate the migration plan phase by phase.
