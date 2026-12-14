# Changelog

All notable changes to **Span** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed
- **Architecture reset (simplify):** Span no longer wraps supergateway. The built-in OAuth 2.1 proxy, passcode/internal-key machinery, WSL dual-realm targets, `span uninstall`, and the runtime downloader are removed; supergateway runs natively and the tunnel provider (cloudflared quick/named, behind a `TunnelProvider` trait) points straight at its port. Release archives bundle pinned Node/supergateway/cloudflared (`runtimes.json`); `span setup` is report-only. Pre-simplify history is preserved on the `archive/oauth-proxy-v0.1` branch.

### Added
- Rebranded crate, binary, config directory (`span`), window title, and OAuth consent pages to **Span**.
- Brand identity assets in `assets/brand/` (transparent logo, mascot, animated GIFs, Windows `.ico`, and GitHub Social Preview banner).
- Span product vision, architecture brief, and handoff gap analysis in `docs/brainstorming/2026-12-12-span-vision-and-handoff.md`.
- Community & release infrastructure (`SECURITY.md`, `CHANGELOG.md`, `CONTRIBUTING.md`, `justfile`, `rustfmt.toml`, GitHub CI & Release workflows).

## [0.1.0] - 2026-12-12

### Added
- Native Rust + CPUI tabbed desktop control window (`Overview`, `Setup`, `Preflight`, `Logs`) with optional OS tray integration.
- Native & WSL2 target detection (distinguishing `NAT` vs `mirrored` networking and Windows `cloudflared` fallback).
- Honest preflight checks (`bun`/`node`, `supergateway --checkConfig`, `cloudflared`, port availability, and upstream reachability).
- Embedded OAuth 2.1 + PKCE (`S256`) + Dynamic Client Registration reverse proxy alongside external OAuth command support.
- Process-tree supervisor (`JobObject` on Windows, `setsid`/PGID on Unix, `SG_TRAY_RUN_ID` on WSL, piped `stdin` keepalive, local-time log timestamps, and severity classification).
