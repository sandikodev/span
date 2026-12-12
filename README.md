# Supergateway Tray

A portable, GPU-free Rust system tray and compact control-center for [`supercorp-ai/supergateway`](https://github.com/supercorp-ai/supergateway), built with [`DEEIX-AI/cpui`](https://github.com/DEEIX-AI/cpui).

## Features

- **System Tray + Compact Control Window:** Runs quietly in the OS notification area/menu bar; closing the window hides it to the tray without stopping active services.
- **Native & WSL Target Detection:** Automatically detects local OS environments and installed WSL2 distributions (checking `networkingMode=mirrored` vs NAT mode and Windows `cloudflared` fallback).
- **Honest Preflight Readiness Checks:** Verifies real availability of `bun`/`node`, `supergateway`, `cloudflared`, `servers.json` (`supergateway --checkConfig`), loopback ports, and upstream HTTP endpoints.
- **Built-in OAuth 2.1 + PKCE Proxy:** Embeds RFC 9728 / RFC 8414 / RFC 7591 (Dynamic Client Registration) + PKCE (`S256`) reverse proxy in Rust for connecting cloud AI clients (`chatgpt.com`, `gemini.google.com`) securely to `127.0.0.1` Supergateway endpoints, or optionally runs an external OAuth script via `SUPERGATEWAY_*` environment variables.
- **Cloudflare Quick Tunnel Supervisor:** Launches `cloudflared tunnel --url ...`, extracts live `https://*.trycloudflare.com` URLs per `servers.json` route, streams logs, and cleans up full process trees on stop/quit.

## Prerequisites on the Selected Target

- [`supergateway`](https://github.com/supercorp-ai/supergateway) in `PATH` + Node.js (`>= 20`) or Bun
- [`cloudflared`](https://developers.cloudflare.com/cloudflare-one/connections/connect-apps/install-and-setup/installation/) in `PATH`
- A `servers.json` config (or use the **Starter** button in the UI to generate one)

> **WSL2 Note:** If running Supergateway inside WSL from the Windows tray app, `networkingMode=mirrored` in `%USERPROFILE%\.wslconfig` lets WSL `cloudflared` reach the Windows OAuth proxy at `127.0.0.1`. On default NAT mode, install `cloudflared` on Windows as well so the tray app can automatically fall back to Windows `cloudflared`.

## Development (Live Rebuild & Relaunch from WSL to Windows)

```bash
./scripts/dev-win-from-wsl.sh
```

Watches `src/`, `assets/`, and `Cargo.toml`, cross-compiles with `cargo-xwin`, replaces the staged Windows executable, and relaunches it in the Windows desktop session.

## Building Portable Standalone Releases

```bash
./scripts/build-release.sh
```

Produces standalone executables in `dist/`:
- `dist/supergateway-tray-windows-x86_64.exe`
- `dist/supergateway-tray-linux-x86_64`

## Configuration

Settings persist to your standard OS config directory (`~/.config/supergateway-tray/config.toml` on Linux, `%APPDATA%\supergateway-tray\config.toml` on Windows).
