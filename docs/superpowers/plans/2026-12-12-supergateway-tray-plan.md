# Supergateway Tray Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `supergateway-tray`, a universal, portable, GPU-free Rust desktop tray & compact control-center application (using `DEEIX-AI/cpui`) that detects Native/WSL environments, verifies real dependency readiness, and manages `supergateway`, OAuth 2.1 + PKCE proxy, and `cloudflared` Quick Tunnel.

**Architecture:** A single portable Rust binary (`cpui` + `cpui-desktop`) supervises the 3-service stack on the active target (`Native OS` or `WSL:<distro>` via `wsl.exe`) while embedding a pure-Rust OAuth 2.1 (PKCE `S256` + RFC 7591 DCR + RFC 9728/8414) reverse proxy. Background supervisor and proxy workers run off the UI thread and wake `cpui` via `AppControl::waker()` / `cpui::Waker` over bounded channels, while `dev-win-from-wsl.sh` provides fast edit-rebuild-relaunch loops from WSL into Windows.

**Tech Stack:** Rust (edition 2024, MSRV 1.89+), `cpui` & `cpui-desktop` (`https://github.com/DEEIX-AI/cpui`, v0.2.1), `tokio` + `hyper` 1.x + `hyper-util` + `http-body-util` (pure-Rust HTTP/SSE reverse proxy), `serde` / `serde_json` / `toml`, `sha2` / `rand` / `base64`, `cargo-xwin` for WSL→Windows cross-compilation.

**Spec:** `/home/dev/.gemini/antigravity-cli/brain/24e603bc-c5c6-41fc-8c33-b9a7cf4ef8a9/supergateway-tray-design.md` (to be copied into `/home/dev/tools/supergateway-tray/docs/superpowers/specs/2026-12-12-supergateway-tray-design.md` in Task 1).

## Global Constraints
- Rust edition `2024`, `rust-version = "1.89"`; zero `unsafe_code` where avoidable (respect `cpui` lint standards, zero C/OpenSSL dependencies so `cargo-xwin` compiles cleanly).
- Zero hardcoded personal usernames, private brand names ("Sandikodev", etc.), or machine-specific paths (`/home/dev/...`).
- Real preflight checks only ("no AI slop"): every green check must come from an executed binary/config/port probe; failures must report exact error + remediation.
- Settled design calls (from builder review):
  1. **WSL2 NAT vs Mirrored:** Detect `networkingMode=mirrored` (and probe loopback reachability). In NAT mode, auto-fallback to native Windows `cloudflared` if present; otherwise fail preflight with exact `.wslconfig` / Windows `cloudflared` remediation (never bind OAuth proxy to `0.0.0.0`).
  2. **Supergateway config mode:** Standardize v1 on `--config <servers.json>` (with starter template generator in UI) + CLI gateway overrides (`--host 127.0.0.1 --port <p> --apiKeyFile <file>`). Multi-entry `servers.json` lists per-entry tunnel URLs in the Connection Card; RFC 9728 metadata reflects the requested resource path.
  3. **OAuth-Tunnel coupling:** Stopping `OAuth 2.1 Proxy` automatically stops `Cloudflare Tunnel` unless `allow_unauthenticated_tunnel = true` is explicitly enabled and confirmed.
  4. **External OAuth proxy contract:** Inject `SUPERGATEWAY_UPSTREAM_URL`, `SUPERGATEWAY_LISTEN_HOST`, `SUPERGATEWAY_LISTEN_PORT`, `SUPERGATEWAY_INTERNAL_KEY_FILE`, `SUPERGATEWAY_PASSCODE_FILE`; probe TCP readiness; enable Passcode controls when `SUPERGATEWAY_PASSCODE_FILE` is readable.
  5. **OAuth state & revocation:** Persist DCR clients and tokens in `oauth-state.json` (`0600` / user-only ACL); `[Regenerate]` rotates passcode **and** immediately revokes all active access/refresh tokens.

## Review Focus
- **WSL2 `wsl.exe -l -q` UTF-16LE output & BOM:** `wsl.exe` emits UTF-16LE with null bytes and `\r\n` on Windows; naive `String::from_utf8_lossy` leaves `\0` between characters and breaks distro detection. *(Pinned in Task 3)*
- **Windows `127.0.0.1` loopback mismatch (`localhost` IPv6 `::1` vs `127.0.0.1`):** Probing `localhost` can hit `::1` while services bind `127.0.0.1`; all probes and proxy upstreams must target `127.0.0.1` explicitly. *(Pinned in Task 3 & Task 4)*
- **SSE (`text/event-stream`) buffering in reverse proxy:** Buffering upstream response bodies breaks MCP Streamable HTTP streaming; `oauth/proxy.rs` must stream frames chunk-by-chunk immediately. *(Pinned in Task 4)*
- **Orphaned child processes inside WSL on app quit/crash:** Killing `wsl.exe` on Windows can leave `supergateway` or `cloudflared` alive inside WSL unless tracked via an isolated PGID/wrapper PID and signaled cleanly. *(Pinned in Task 5)*
- **External `servers.json` invalid JSONC / conflicting `host`/`port`:** `servers.json` may contain JSONC comments, trailing commas, or `"host": "0.0.0.0"`; preflight must validate via `supergateway --checkConfig` and warn/override safely without silently editing user's file. *(Pinned in Task 2 & Task 3)*

---

## File Structure

- `Cargo.toml` — Crate manifest, pure-Rust dependencies, `[profile.dev.package."*"] opt-level = 2` (for responsive `cpui` dev builds), `[profile.release]` LTO + strip.
- `assets/icon-256.png` — Embedded tray & window icon (copied from verified 256×256 transparent PNG).
- `src/lib.rs` — Exports modular subsystems (`config`, `platform`, `oauth`, `supervisor`, `app`) for unit & integration testing.
- `src/main.rs` — CLI flags (`--minimized`, `--config`), `SingleInstance::acquire`, `cpui::run` / `run_in_background` entrypoint.
- `src/config.rs` — `AppConfig`, `TargetMode`, `OAuthMode`, `servers.json` entry parser (JSON/JSONC), starter `servers.json` generator, OS config path resolution, restrictive file permissions helper.
- `src/platform/detect.rs` — OS detection, WSL distro parser (including UTF-16LE decoding), `.wslconfig` `networkingMode` inspection, common tool path discovery.
- `src/platform/preflight.rs` — `PreflightReport`, `CheckItem`, `CommandRunner` trait (for unit-testable deterministic checks + real OS execution), binary/version checks, `--checkConfig`, port availability, upstream HTTP probe.
- `src/oauth/store.rs` — `OAuthStore` (DCR clients, auth codes, access/refresh tokens, passcode rotation + full revocation, `oauth-state.json` persistence).
- `src/oauth/proxy.rs` — Pure-Rust `hyper` 1.x HTTP/1.1 reverse proxy + OAuth 2.1 endpoints (`/.well-known/*`, `/oauth/register`, `/oauth/authorize`, `/oauth/token`), PKCE `S256`, streaming response passthrough, internal API key injection.
- `src/supervisor/process.rs` — `ManagedProcess`, `CommandSpec`, cross-platform process spawn & tree/PGID termination (Unix/WSL/Windows), non-blocking line reader.
- `src/supervisor/stack.rs` — `StackController`, 3-service state machine (`Supergateway`, `OAuthProxy`, `CloudflareTunnel`), `trycloudflare.com` URL parser, OAuth-stops-tunnel enforcement, bounded log ring-buffer (`VecDeque`), health polling.
- `src/app.rs` — `SupergatewayApp` implementing `cpui::App` (`Tray`, `TrayMenu`, `Window::MAIN`, compact ergonomic layout, `Waker`-driven updates).
- `scripts/dev-win-from-wsl.sh` — File-watching live rebuild & auto-relaunch loop from WSL to Windows (`cargo xwin`).
- `scripts/build-release.sh` — Portable release build script (`x86_64-pc-windows-msvc` & `x86_64-unknown-linux-gnu`).
- `README.md` — Usage, dependencies, WSL/Windows setup, dev workflow, portable build instructions.

---

### Task 1: Project Scaffolding, Dual-Target Build Check & Embedded Icon

**Files:**
- Create: `/home/dev/tools/supergateway-tray/Cargo.toml`
- Create: `/home/dev/tools/supergateway-tray/assets/icon-256.png`
- Create: `/home/dev/tools/supergateway-tray/src/lib.rs`
- Create: `/home/dev/tools/supergateway-tray/src/main.rs`
- Create: `/home/dev/tools/supergateway-tray/docs/superpowers/specs/2026-12-12-supergateway-tray-design.md`
- Create: `/home/dev/tools/supergateway-tray/docs/superpowers/plans/2026-12-12-supergateway-tray-plan.md`

**Interfaces:**
- Produces: Cargo workspace/crate at `/home/dev/tools/supergateway-tray` with `cpui`, `cpui-desktop`, `tokio`, `hyper`, `hyper-util`, `http-body-util`, `serde`, `serde_json`, `toml`, `sha2`, `rand`, `base64`, `urlencoding`, `json5` (or `jsonc` strip helper), `dirs`.

- [ ] **Step 1: Initialize repository and copy spec, plan, and embedded icon**
  - `git init /home/dev/tools/supergateway-tray`
  - Copy approved spec, this plan, and `/home/dev/tools/supergateway-remote/sandikodev-supergateway-icon-256.png` → `assets/icon-256.png`.
- [ ] **Step 2: Write `Cargo.toml` with pure-Rust dependencies and CPUI dev/release profiles**
  - Pin `edition = "2024"`, `rust-version = "1.89"`, `cpui` & `cpui-desktop` from `https://github.com/DEEIX-AI/cpui` (`tag`/`branch = "main"` or locked revision in `Cargo.lock`), `[profile.dev.package."*"] opt-level = 2`, `[profile.release]` (`opt-level = 2`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`).
  - Add `[target.'cfg(windows)'.dependencies]` (`windows-sys` only if needed for JobObject/process groups).
- [ ] **Step 3: Write minimal `src/lib.rs` and `src/main.rs` smoke app**
  - `src/main.rs`: loads `Bitmap::from_png(include_bytes!("../assets/icon-256.png"))` and verifies `SingleInstance::acquire("io.supergateway.tray")` + `cpui::run` compiles.
- [ ] **Step 4: Verify compilation on BOTH Linux and Windows (`cargo-xwin`)**
  - Run: `cargo check --target x86_64-unknown-linux-gnu` → Expected: PASS (0 errors)
  - Run: `cargo xwin check --target x86_64-pc-windows-msvc` → Expected: PASS (0 errors)
- [ ] **Step 5: Commit**
  - `git add -A && git commit -m "chore: scaffold supergateway-tray with cpui and dual-target build"`

---

### Task 2: Config Schema, Starter `servers.json` Generator & Entry Discovery

**Files:**
- Create: `/home/dev/tools/supergateway-tray/src/config.rs`
- Test: inline `#[cfg(test)] mod tests` in `src/config.rs`

**Interfaces:**
- Consumes: standard OS directories (`dirs::config_dir`)
- Produces:
  - `pub enum TargetPreference { Auto, Native, Wsl(Option<String>) }`
  - `pub enum OAuthMode { BuiltIn, External { command: String }, Disabled }`
  - `pub struct AppConfig { pub target: TargetPreference, pub supergateway_port: u16, pub oauth_port: u16, pub config_path: PathBuf, pub oauth_mode: OAuthMode, pub allow_unauthenticated_tunnel: bool, pub extra_tunnel_args: Vec<String>, pub external_oauth_passcode_file: Option<PathBuf> }`
  - `pub struct ServerEndpoint { pub name: String, pub route_path: String, pub transport: String }`
  - `pub fn parse_servers_json(raw: &str) -> Result<Vec<ServerEndpoint>, String>`
  - `pub fn starter_servers_json(os_hint: &str) -> String`
  - `pub fn strip_jsonc_comments_and_trailing_commas(raw: &str) -> String`
  - `pub fn write_secret_file(path: &Path, content: &str) -> std::io::Result<()>`

- [ ] **Step 1: Write failing unit tests in `src/config.rs`**
  - `test_config_roundtrip_toml`: serializes/deserializes `AppConfig` with `TargetPreference::Wsl(Some("Ubuntu".into()))` and `OAuthMode::BuiltIn`.
  - `test_parse_single_and_multi_entry_jsonc_servers`: parses JSONC with `//` comments, `/* */` blocks, and trailing commas; verifies single entry with `"path": "/"` and `"streamableHttpPath": "/mcp"` yields `route_path == "/mcp"`, and multi-entry `mcpServers` (`git` + `fs`) yields `/git/mcp` and `/fs/sse`.
  - `test_parse_servers_json_rejects_empty_or_invalid`: returns clear `Err` for `{}` or invalid JSON.
  - `test_starter_servers_json_valid`: output parses cleanly via `parse_servers_json` and has no hardcoded personal paths.
- [ ] **Step 2: Run tests to verify they fail**
  - Run: `cargo test config::tests` → Expected: FAIL (not implemented)
- [ ] **Step 3: Implement `src/config.rs`**
  - Implement JSONC comment/trailing-comma stripping safely (respecting string literals), `parse_servers_json`, `AppConfig::load_or_default`, `AppConfig::save`, and `write_secret_file` (`0600` on Unix via `std::os::unix::fs::PermissionsExt`).
- [ ] **Step 4: Run tests to verify they pass**
  - Run: `cargo test config::tests` → Expected: PASS
- [ ] **Step 5: Commit**
  - `git add src/config.rs src/lib.rs && git commit -m "feat: add AppConfig, JSONC servers.json parser, and secret file helpers"`

---

### Task 3: Target Auto-Detection & Honest Preflight Engine

**Files:**
- Create: `/home/dev/tools/supergateway-tray/src/platform/mod.rs`
- Create: `/home/dev/tools/supergateway-tray/src/platform/detect.rs`
- Create: `/home/dev/tools/supergateway-tray/src/platform/preflight.rs`
- Test: unit tests in `src/platform/detect.rs` & `src/platform/preflight.rs`

**Interfaces:**
- Consumes: `crate::config::{AppConfig, TargetPreference, parse_servers_json}`
- Produces:
  - `pub enum ResolvedTarget { WindowsNative, UnixNative, Wsl { distro: String, mirrored_networking: bool } }`
  - `pub struct EnvironmentScan { pub available_targets: Vec<ResolvedTarget>, pub recommended: ResolvedTarget }`
  - `pub trait CommandRunner: Send + Sync { fn run(&self, target: &TargetEnv, program: &str, args: &[&str]) -> CmdResult; }`
  - `pub enum CheckStatus { Ok, Warning, Error }`
  - `pub struct PreflightItem { pub name: String, pub status: CheckStatus, pub detail: String, pub remediation: Option<String> }`
  - `pub struct PreflightReport { pub items: Vec<PreflightItem>, pub use_windows_cloudflared_fallback: bool, pub endpoints: Vec<ServerEndpoint> }`
  - `pub fn parse_wsl_list_utf16(bytes: &[u8]) -> Vec<String>`
  - `pub fn parse_wslconfig_mirrored(ini: &str) -> bool`
  - `pub fn run_preflight(cfg: &AppConfig, target: &ResolvedTarget, runner: &dyn CommandRunner) -> PreflightReport`

- [ ] **Step 1: Write failing unit tests in `detect.rs` & `preflight.rs`**
  - `test_parse_wsl_list_utf16_handles_bom_nulls_and_blank_lines`: decodes `"Ubuntu\r\nUbuntu-24.04\r\n"` encoded as UTF-16LE with BOM into `vec!["Ubuntu", "Ubuntu-24.04"]`.
  - `test_parse_wslconfig_mirrored`: verifies `networkingMode=mirrored` (case-insensitive, with `[wsl2]` section & comments) returns `true`; missing or `nat` returns `false`.
  - `test_preflight_reports_real_failure_when_cloudflared_missing`: mock `CommandRunner` returning non-zero for `cloudflared --version` yields `CheckStatus::Error` with install remediation (never `Ok`).
  - `test_preflight_wsl_nat_mode_falls_back_to_windows_cloudflared_or_fails`: in `Wsl { mirrored_networking: false }`, if Windows `cloudflared` succeeds → `use_windows_cloudflared_fallback == true` + `CheckStatus::Warning` explaining fallback; if missing → `CheckStatus::Error` instructing `.wslconfig` `networkingMode=mirrored` or Windows `cloudflared` install.
  - `test_preflight_runs_check_config_and_flags_non_loopback_bind`: validates `supergateway --config ... --checkConfig` failure surfaces exact error line, and `127.0.0.1` TCP bind checks detect port collision.
- [ ] **Step 2: Run tests to verify they fail**
  - Run: `cargo test platform::` → Expected: FAIL
- [ ] **Step 3: Implement `detect.rs` and `preflight.rs`**
  - Include real `OsCommandRunner` (expanding `PATH` with `~/.local/bin`, `~/.bun/bin`, `~/.cargo/bin` on Unix/WSL and `scoop/shims` on Windows; probing `127.0.0.1:<port>` explicitly, never `localhost`).
- [ ] **Step 4: Run tests to verify they pass**
  - Run: `cargo test platform::` → Expected: PASS
- [ ] **Step 5: Commit**
  - `git add src/platform src/lib.rs && git commit -m "feat: add WSL/native detection and deterministic preflight engine"`

---

### Task 4: Built-in OAuth 2.1 + PKCE + DCR Reverse Proxy

**Files:**
- Create: `/home/dev/tools/supergateway-tray/src/oauth/mod.rs`
- Create: `/home/dev/tools/supergateway-tray/src/oauth/store.rs`
- Create: `/home/dev/tools/supergateway-tray/src/oauth/proxy.rs`
- Test: unit & loopback integration tests in `src/oauth/`

**Interfaces:**
- Consumes: `crate::config::write_secret_file`
- Produces:
  - `pub struct OAuthStore { ... }` (`new`, `load_or_init`, `passcode()`, `regenerate_passcode()` -> rotates passcode & clears all `access_tokens` + `refresh_tokens` + persists atomically)
  - `pub struct ProxyHandle { pub listen_addr: SocketAddr, pub shutdown_tx: ... }`
  - `pub async fn start_oauth_proxy(listen_port: u16, upstream_port: u16, internal_api_key: String, store: Arc<Mutex<OAuthStore>>) -> Result<ProxyHandle, String>`

- [ ] **Step 1: Write failing tests for `OAuthStore` and `proxy.rs`**
  - `test_regenerate_passcode_revokes_all_active_tokens`: after issuing an access + refresh token, `regenerate_passcode()` changes the passcode and rejects both previously issued tokens.
  - `test_oauth_full_pkce_flow_and_sse_streaming_proxy`: starts a mock local upstream HTTP server (checking `Authorization: Bearer <internal_api_key>` and streaming two delayed `text/event-stream` events) and `start_oauth_proxy(0, ...)` on `127.0.0.1`:
    1. Unauthenticated `POST /mcp` returns `401` with `WWW-Authenticate: Bearer ... resource_metadata="http://.../mcp"`
    2. `GET /.well-known/oauth-protected-resource/mcp` returns valid `resource` matching host + `/mcp`
    3. `POST /oauth/register` returns `201` with `client_id`
    4. `GET /oauth/authorize` + `POST /oauth/authorize` with passcode returns `302` with `code`
    5. `POST /oauth/token` verifies PKCE `S256` and returns `access_token` + `refresh_token`
    6. Authorized `POST /mcp` injects `internal_api_key`, strips browser `Origin`/`Sec-Fetch-Site`, and receives the streamed SSE events without waiting for stream close.
- [ ] **Step 2: Run tests to verify they fail**
  - Run: `cargo test oauth::` → Expected: FAIL
- [ ] **Step 3: Implement `store.rs` and `proxy.rs`**
  - Implement constant-time passcode comparison, RFC 7591 DCR, RFC 8414 & RFC 9728 metadata using `X-Forwarded-Proto` / `Cf-Visitor` / `*.trycloudflare.com` HTTPS scheme detection, `hyper` 1.x streaming forwarder.
- [ ] **Step 4: Run tests to verify they pass**
  - Run: `cargo test oauth::` → Expected: PASS
- [ ] **Step 5: Commit**
  - `git add src/oauth src/lib.rs && git commit -m "feat: add built-in OAuth 2.1 PKCE/DCR streaming reverse proxy"`

---

### Task 5: Cross-Platform Process Supervisor & 3-Service Stack Coordinator

**Files:**
- Create: `/home/dev/tools/supergateway-tray/src/supervisor/mod.rs`
- Create: `/home/dev/tools/supergateway-tray/src/supervisor/process.rs`
- Create: `/home/dev/tools/supergateway-tray/src/supervisor/stack.rs`
- Test: unit tests in `src/supervisor/`

**Interfaces:**
- Consumes: `crate::config::AppConfig`, `crate::platform::{ResolvedTarget, PreflightReport}`, `crate::oauth::{OAuthStore, start_oauth_proxy}`
- Produces:
  - `pub enum ServiceId { Supergateway, OAuthProxy, Tunnel }`
  - `pub enum ServiceState { Stopped, Starting, Running, Failed(String) }`
  - `pub struct LogEntry { pub timestamp: String, pub service: ServiceId, pub line: String, pub is_err: bool }`
  - `pub struct StackSnapshot { pub supergateway: ServiceState, pub oauth_proxy: ServiceState, pub tunnel: ServiceState, pub tunnel_url: Option<String>, pub endpoints: Vec<String>, pub logs: Vec<LogEntry> }`
  - `pub struct StackController { ... }` (`new(wake: Box<dyn Fn() + Send + Sync>)`, `start_all(&AppConfig, &ResolvedTarget, &PreflightReport)`, `stop_all()`, `start_service(ServiceId, ...)`, `stop_service(ServiceId)`, `snapshot() -> StackSnapshot`, `regenerate_passcode()`, `passcode() -> String`)

- [ ] **Step 1: Write failing tests in `src/supervisor/`**
  - `test_extract_trycloudflare_url`: parses `https://abc-xyz-123.trycloudflare.com` from realistic `cloudflared` stderr banner lines and ignores unrelated URLs.
  - `test_stopping_oauth_stops_tunnel_when_unauth_disallowed`: verifies `stop_service(ServiceId::OAuthProxy)` transitions `Tunnel` to `Stopped` when `allow_unauthenticated_tunnel == false`.
  - `test_external_oauth_env_injection`: verifies external OAuth command receives `SUPERGATEWAY_UPSTREAM_URL`, `SUPERGATEWAY_LISTEN_HOST`, `SUPERGATEWAY_LISTEN_PORT`, `SUPERGATEWAY_INTERNAL_KEY_FILE`, and `SUPERGATEWAY_PASSCODE_FILE`.
  - `test_unix_process_group_cleanup_no_orphan`: spawns a shell spawning a child `sleep 60` via `ManagedProcess`, calls `stop()`, and confirms the child PID is terminated.
- [ ] **Step 2: Run tests to verify they fail**
  - Run: `cargo test supervisor::` → Expected: FAIL
- [ ] **Step 3: Implement `process.rs` and `stack.rs`**
  - Unix/WSL: wrap WSL commands with a PGID marker (`setsid` / `kill -TERM -$PGID` then `KILL`) so stopping `wsl.exe` never orphans `supergateway` or `cloudflared` inside WSL.
  - Windows: assign spawned child processes to a Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) or `taskkill /PID <pid> /T /F` fallback.
  - Bound log buffer at 500 lines (`VecDeque<LogEntry>`) and invoke `wake()` callback on state/URL/log updates.
- [ ] **Step 4: Run tests to verify they pass**
  - Run: `cargo test supervisor::` → Expected: PASS
- [ ] **Step 5: Commit**
  - `git add src/supervisor src/lib.rs && git commit -m "feat: add process tree supervisor and 3-service stack coordinator"`

---

### Task 6: CPUI Tray & Compact Ergonomic Control Window

**Files:**
- Create: `/home/dev/tools/supergateway-tray/src/app.rs`
- Modify: `/home/dev/tools/supergateway-tray/src/main.rs`
- Modify: `/home/dev/tools/supergateway-tray/src/lib.rs`

**Interfaces:**
- Consumes: `crate::config`, `crate::platform`, `crate::supervisor::StackController`, `cpui`, `cpui_desktop::{Tray, TrayMenu, TrayItem, TrayEvent, SingleInstance, Acquired}`
- Produces: `pub struct SupergatewayApp` implementing `cpui::App`

- [ ] **Step 1: Implement `SupergatewayApp` layout and tray menu in `src/app.rs`**
  - `Tray::new("io.supergateway.tray", &embedded_icon())` + `tray.wake_with(app.waker())`.
  - Tray items: `Open Control Window`, `Start All` / `Stop All`, `Copy MCP URL`, `Copy OAuth Passcode`, `Quit`.
  - Main window (`Options::new("Supergateway Tray").size(500, 640)`):
    - Header with mascot icon, status badge, and `Start All` / `Stop All` button.
    - Target selector (`Auto` / detected WSL distros / `Native`), config path input + `Browse` + `Create Starter` + `Re-check`.
    - Real Preflight Checklist card (`✓` / `!` / `✗` + exact detail/remediation text).
    - 3-row Services card (`Supergateway`, `OAuth 2.1 Proxy`, `Cloudflare Tunnel`) with individual `Start/Stop` and port/mode badges.
    - Connection card: per-entry tunnel URLs with `[Copy]`, masked OAuth passcode with `[Show]` / `[Copy]` / `[Regenerate]`.
    - Collapsible Logs drawer with filter tabs (`All` / `Supergateway` / `OAuth` / `Tunnel`) + `[Clear]`.
  - Closing window hides/leaves tray running; `Quit` calls `stack.stop_all()` before `app.quit()`.
  - `SingleInstance` activations focus/reopen `Window::MAIN`.
- [ ] **Step 2: Wire `src/main.rs` (`--minimized`, `--config`, `SingleInstance::acquire`)**
  - Call `stack.stop_all()` on clean exit as safety net.
- [ ] **Step 3: Verify compile & tests across BOTH targets**
  - Run: `cargo test` → Expected: PASS
  - Run: `cargo xwin check --target x86_64-pc-windows-msvc` → Expected: PASS
- [ ] **Step 4: Commit**
  - `git add src/app.rs src/main.rs src/lib.rs && git commit -m "feat: build cpui tray icon and compact supergateway control window"`

---

### Task 7: Live Dev Reload Workflow (`WSL → Windows`), Portable Release Scripts & Docs

**Files:**
- Create: `/home/dev/tools/supergateway-tray/scripts/dev-win-from-wsl.sh`
- Create: `/home/dev/tools/supergateway-tray/scripts/build-release.sh`
- Create: `/home/dev/tools/supergateway-tray/README.md`

**Interfaces:**
- Consumes: built binaries in `target/`
- Produces: standalone `dist/supergateway-tray-windows-x86_64.exe` and `dist/supergateway-tray-linux-x86_64`

- [ ] **Step 1: Write `scripts/dev-win-from-wsl.sh`**
  - Watches `src/`, `Cargo.toml`, `assets/`; runs `cargo xwin build --target x86_64-pc-windows-msvc`; kills previous `supergateway-tray.exe` via `taskkill.exe`; copies `.exe` to a Windows temp run path (so `cargo` never hits Windows file locking on the next rebuild!) and launches it in the Windows desktop session.
- [ ] **Step 2: Write `scripts/build-release.sh` and `README.md`**
  - `build-release.sh`: runs `cargo test`, `cargo build --release --target x86_64-unknown-linux-gnu`, and `cargo xwin build --release --target x86_64-pc-windows-msvc`, placing portable binaries in `dist/`.
  - `README.md`: documents dependencies, WSL2 mirrored vs NAT notes, OAuth passcode flow for `chatgpt.com`/`gemini.google.com`, dev live-reload script, and portable build commands.
- [ ] **Step 3: Run full verification**
  - Run: `cargo test` → Expected: ALL PASS
  - Run: `./scripts/build-release.sh` → Expected: `dist/supergateway-tray-windows-x86_64.exe` and `dist/supergateway-tray-linux-x86_64` produced cleanly.
  - Smoke-test launching the built Windows `.exe` on the Windows host (`Start-Process` + verify tray/window process stays responsive and exits cleanly).
- [ ] **Step 5: Commit**
  - `git add scripts README.md && git commit -m "chore: add WSL-to-Windows live dev runner, release script, and docs"`

---

## Self-Review Check Notes
- Spec coverage: All 5 goals, all 3 settled builder decisions + 2 minor decisions, and all 5 Review Focus failure modes map directly to dedicated tasks and tests above.
- Consistency check: `TargetPreference`, `ResolvedTarget`, `PreflightReport`, `OAuthStore`, `StackController`, and `ServiceId` signatures match across Tasks 2–6.
