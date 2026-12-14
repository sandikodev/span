# Current task — post-simplify architecture

Status: simplify Phases 0–3 implemented on `main`.

- Phase 0: pre-simplify tree archived on `archive/oauth-proxy-v0.1`;
  three salvage guards (cwd/spawn/build-watch) kept on main.
- Phase 1: OAuth proxy + internal-key machinery removed;
  supergateway native, tunnel → supergateway port.
- Phase 2: native-only targets (WSL dual-realm removed),
  `span uninstall` deleted, god modules split
  (cli/{doctor,status,info,setup,config_cmd}, servers.rs,
  supervisor/{supergateway,tunnel} with TunnelProvider trait).
- Phase 3: runtime installer deleted (report-only `span setup`),
  bundled pinned runtimes in Linux tarball / Windows zip via
  `runtimes.json`, README/CHANGELOG rewritten, this loop slimmed.

Next candidates (owner's call):
- Refresh `v0.1.0-alpha.1` release assets from current main
  (workflow_dispatch; publish job is tag-only, assets replaced in place).
- Smoke the Windows zip on a clean machine/VM (bundled detection).
- MSI bundling (today MSI/deb are binaries-only by design).
- Additional tunnel providers (trait is ready; none stubbed).
- Deferred: preflight additionally probes versions through its
  CommandRunner abstraction while the detector probes directly —
  accepted duplication for testability; revisit only if touching.
