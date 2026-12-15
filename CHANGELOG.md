# Changelog

All notable changes to **Span** are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Multi-device **Span Agent** documentation suite (`docs/guides/`) and live-synced AstroJS + Starlight site pipeline (`.github/workflows/pages.yml` + `site` branch).
- Docker Windows 11 VM live hot-reload watcher helper (`scripts/dev-win-vm.sh`) for local cross-compiled GUI & installer verification.

## [0.1.0-alpha.1] - 2026-12-15

### Added
- Bundled release packages (`span-0.1.0-linux-x86_64.tar.gz`, `span-0.1.0-windows-x86_64.zip`, `span-0.1.0-x86_64.msi`, `span_0.1.0-1_amd64.deb`, plus `SHA256SUMS`) shipping pinned `Node 22.21.0`, `supergateway 4.4.0`, and `cloudflared 2026.12.0` under `./runtimes/`.
- Windows MSI installer (`wix/main.wxs`) with MIT license dialog, Add/Remove Programs metadata, same-version upgrade support, Start Menu shortcuts, and harvested `./runtimes/` directory.
- Persistent GUI diagnostics log (`gui.log`), panic hook, and `launch_ui` readiness check on Windows and Linux.

### Changed
- **Architecture reset (simplify):** Span no longer wraps `supergateway`. The embedded OAuth 2.1 proxy, passcode/internal-key machinery, WSL dual-realm target switching, `span uninstall`, and runtime downloader were removed; `supergateway` runs natively and the tunnel provider points straight at its port. Pre-simplify history remains preserved on `archive/oauth-proxy-v0.1`.

## [0.1.0] - 2026-12-12

### Added
- Initial Rust + CPUI desktop control center and cross-platform process supervisor foundation.
- Native diagnostics (`span doctor`), structured CLI (`--json`), and brand assets under `assets/brand/`.
