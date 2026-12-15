# CLI & Configuration Reference

## Commands

| Command | Description |
| :--- | :--- |
| `span config init` | Create default `config.toml` and starter `servers.json` (never overwrites existing files) |
| `span setup` | Report detection of `node`/`bun`, `supergateway`, and `cloudflared` (`bundled` vs `system`) |
| `span doctor` | Run readiness checks, validate `servers.json` via `supergateway --checkConfig`, and warn on unauthenticated tunnels |
| `span start` | Launch `supergateway` + tunnel in background and print the public HTTPS URL |
| `span stop` | Stop the supervisor cleanly (`--force` kills a stuck tree) |
| `span restart` | Cleanly stop and restart the stack |
| `span status` | Print supervisor PID, service health, auth posture, and active tunnel URL |
| `span logs [-n N] [-f]` | Show or follow `stack.log` |
| `span info` | Show host OS, arch, config paths, and resolved tool binaries |
| `span tunnel login` | Launch `cloudflared tunnel login` browser flow for named tunnels |
| `span ui` | Launch the desktop CPUI control window (default when invoked without arguments on a display session) |
| `span version` | Show Span version, commit hash, and Rust toolchain target |

Add `--json` to any CLI command for machine-readable output (`schema_version: 1`), or pass `--config <path>` / `--servers <path>` to override file locations.

---

## `config.toml`

Default platform locations:
- **Linux / macOS:** `~/.config/span/config.toml`
- **Windows:** `%APPDATA%\span\config.toml`

```toml
supergateway_port = 8000
tunnel_provider = "cloudflared"

# Pass extra flags directly to native supergateway (recommended: API key auth)
supergateway_extra_args = ["--apiKeyFile", "/home/alice/.config/span/api-keys.txt"]

# Optional extra flags passed to cloudflared
extra_tunnel_args = []

# Optional: switch from quick tunnel to a persistent named tunnel
# tunnel_token_file = "/home/alice/.config/span/tunnel.token"
# tunnel_hostname = "laptop.yourdomain.com"
```

---

## Bundled Runtimes (`runtimes.json`)

Release tarballs (`.tar.gz`) and Windows archives (`.zip`, `.msi`) bundle pinned versions in `./runtimes/` right beside the `span` executable:

- `Node.js` `22.21.0`
- `supergateway` `4.4.0`
- `cloudflared` `2026.12.0`

System binaries on your `PATH` always take precedence when installed; bundled runtimes act as a zero-setup fallback.
