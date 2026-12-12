# Supergateway Tray

A portable, GPU-free Rust system tray and compact control-center for [`supercorp-ai/supergateway`](https://github.com/supercorp-ai/supergateway), built with [`DEEIX-AI/cpui`](https://github.com/DEEIX-AI/cpui).

## Features

- **System Tray + Tabbed Control Window:** Runs in the OS notification area/menu bar (or cleanly in Window mode when no tray host is present, such as WSLg) with focused **`Overview`**, **`Setup`**, **`Preflight`**, and **`Logs`** tabs.
- **Native & WSL2 Target Detection:** Detects local Linux/macOS/Windows runtimes and installed WSL2 distributions (checking `networkingMode=mirrored` vs NAT mode and Windows `cloudflared` fallback), hiding redundant selectors when only a single runtime exists.
- **Honest Preflight Readiness Checks:** Verifies real availability of `bun`/`node`, `supergateway`, `cloudflared`, `servers.json` (`supergateway --checkConfig`), loopback ports, and upstream local endpoints.
- **Built-in OAuth 2.1 + PKCE Proxy:** Embeds RFC 9728 / RFC 8414 / RFC 7591 (Dynamic Client Registration) + PKCE (`S256`) reverse proxy in Rust for connecting cloud AI clients (`chatgpt.com`, `gemini.google.com`) securely to `127.0.0.1` Supergateway endpoints, or runs an external OAuth command via `SUPERGATEWAY_*` environment variables.
- **Cloudflare Quick Tunnel Supervisor:** Launches `cloudflared tunnel --url ...`, extracts live `https://*.trycloudflare.com` URLs per `servers.json` route, streams service logs, and cleans up full process trees on stop/quit.

## Prerequisites on the Selected Target

- [`supergateway`](https://github.com/supercorp-ai/supergateway) in `PATH` + Node.js (`>= 20`) or Bun
- [`cloudflared`](https://developers.cloudflare.com/cloudflare-one/connections/connect-apps/install-and-setup/installation/) in `PATH`
- A `servers.json` config (or click **Create Starter servers.json** inside the app)

> **WSL2 Note:** If running Supergateway inside WSL from the Windows tray app, `networkingMode=mirrored` in `%USERPROFILE%\.wslconfig` lets WSL `cloudflared` reach the Windows OAuth proxy at `127.0.0.1`. On default NAT mode, install `cloudflared` on Windows as well so the tray app can automatically fall back to Windows `cloudflared`.

## Development Workflow

This repository uses [`just`](https://github.com/casey/just) + [`watchexec`](https://github.com/watchexec/watchexec) for idiomatic Rust workflows (falling back gracefully if not installed):

```bash
# Run once
cargo run
# or
just run

# Auto-rebuild and restart GUI on file changes (Linux / macOS / WSLg)
just dev

# Auto-rebuild and relaunch Windows .exe from WSL (via cargo-xwin)
just dev-win

# Run format check, clippy (-D warnings), tests, and Windows cross-check
just check
```

> **WSLg Note (X11 fallback):** If WSLg's Wayland compositor (`weston`) experiences instability with CSD subsurfaces on your machine, ensure `libxkbcommon-x11` is installed (`sudo apt install libxkbcommon-x11-dev`) and launch with `env -u WAYLAND_DISPLAY cargo run` to use XWayland.

## Building Portable Standalone Releases

```bash
just release
# or: ./scripts/build-release.sh
```

Produces standalone executables in `dist/`:
- `dist/supergateway-tray-windows-x86_64.exe`
- `dist/supergateway-tray-linux-x86_64`

## Configuration

Settings persist to your standard OS config directory (`~/.config/supergateway-tray/config.toml` on Linux, `%APPDATA%\supergateway-tray\config.toml` on Windows).

## Contributing, Roadmap & License

- [docs/brainstorming/2026-12-12-span-vision-and-handoff.md](docs/brainstorming/2026-12-12-span-vision-and-handoff.md) — Span product vision, architecture brief, and current repository handoff / gap analysis for evolving this foundation beyond `supergateway-tray`.
- [CONTRIBUTING.md](CONTRIBUTING.md) — Architecture notes, dev recipes, and PR checks.  
- Licensed under the [MIT License](LICENSE).
