# Span — learned patterns (short)

- [status] Health comes from the service's own signal (tunnel =
  assigned public URL), never from a loopback port it does not have.
- [platform] One PATH source for detection and spawn: detection
  must predict launch (`ensure_managed_path` at process entry).
- [packaging] Bundled layout is a contract:
  `<exe-dir>/runtimes/{bin/cloudflared, supergateway/, node-v<ver>-<plat>/}`
  — detector (`src/platform/runtime.rs`) and packaging
  (`scripts/package-linux.sh`, release workflow) must agree.
  Pins live in `runtimes.json`.
- [diagnostics] Errors must say what to do next; no silent
  rotation, eviction, or fallback that hides a broken install.
