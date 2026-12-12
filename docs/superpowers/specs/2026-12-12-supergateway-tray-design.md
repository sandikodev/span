# Design Specification: `supergateway-tray`

**Date:** 2026-12-12  
**Status:** Approved  
**Proposed Repository Path:** `/home/dev/tools/supergateway-tray` (standalone Rust project, separate from `/home/dev/tools/supergateway`)

---

## 1. Intent & Why

Running `supercorp-ai/supergateway` for remote cloud AI clients (`chatgpt.com`, `gemini.google.com`, Claude, etc.) typically involves coordinating multiple moving parts:
1. **Supergateway** (`supergateway --config servers.json` or CLI flags) serving Streamable HTTP / SSE / WS.
2. **OAuth 2.1 + PKCE Proxy** (required by cloud web connectors like `gemini.google.com` and `chatgpt.com` to protect host-level MCP tools).
3. **Cloudflare Quick Tunnel** (`cloudflared tunnel --url ...`) generating an HTTPS `*.trycloudflare.com` URL on each start.

Managing these across terminals—especially when the user keeps a clean host setup on **Windows + WSL** (running Supergateway/Node/Bun/cloudflared inside WSL while interacting from the Windows desktop, or running natively on Windows/Linux/macOS)—is tedious and error-prone.

**`supergateway-tray`** is a general-purpose, open-source, portable native Rust desktop & system-tray companion for anyone using `supercorp-ai/supergateway`. It uses **`cpui` (`DEEIX-AI/cpui`)** for GPU-free immediate-mode UI and native tray/single-instance integration (`cpui-desktop`).

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- **Universal & Public-Ready:** Zero hardcoded personal usernames, directories, or private branding. Usable out-of-the-box by any Supergateway user on **Windows** (managing native Windows or WSL targets), **Linux** (X11/Wayland desktop environments), and **macOS**.
- **System Tray + Compact Ergonomic Window:**
  - Lives quietly in the OS system tray (`Tray` + `SingleInstance` from `cpui-desktop`).
  - Closing the window hides it to the tray without stopping running services; `Quit` in the tray cleanly terminates managed child process trees before exiting.
  - Compact control window (`~500×640` default, resizable) showing at a glance: runtime target, real preflight readiness, the 3-service stack status & toggles, live tunnel MCP URL + OAuth passcode with 1-click Copy, and filtered per-service logs.
- **Target Auto-Detection (Native vs. WSL):**
  - On Windows, automatically detects whether `supergateway` / `cloudflared` are available natively on Windows, inside one or more installed WSL2 distros (`wsl.exe -l -q`), or both, and lets the user switch or save their preferred target.
  - On Linux/macOS, runs natively against the local environment.
- **Honest Preflight Readiness Checks ("No AI Slop"):**
  - Verifies real availability and versions of every required dependency on the selected target before launching:
    - `supergateway` binary/command (`--version`)
    - JS runtime (`bun` or `node`, if needed by `supergateway` or scripts)
    - `cloudflared` (`--version`)
    - Selected `servers.json` existence and real validation via `supergateway --config <path> --checkConfig`
    - Optional upstream HTTP/port reachability probes for HTTP MCP entries declared in `servers.json` (e.g. `http://127.0.0.1:8001/mcp`)
  - Displays exact detected paths, versions, and actionable fix hints when any check fails. Never fakes green checkmarks.
- **Built-in OAuth 2.1 + PKCE Proxy (plus External Proxy Option):**
  - Embeds a lightweight RFC 9728 / RFC 8414 / RFC 7591 (DCR) + PKCE (`S256`) reverse proxy natively in Rust so any user gets secure OAuth login for `gemini.google.com` & `chatgpt.com` with **zero extra JS scripts** required—while still supporting an external proxy command/script if configured.
- **Development Live Reload & Portable Deployment:**
  - **Development:** Fast incremental WSL↔Windows edit-build-restart workflow (`cargo-xwin` or Windows `cargo.exe` watcher) that automatically replaces the running tray instance via `SingleInstance` / process handoff.
  - **Deployment:** Standalone portable release binary (`supergateway-tray.exe` on Windows, `supergateway-tray` on Linux/macOS) with embedded PNG icon assets (`include_bytes!`).

### Non-Goals
- Not a full terminal emulator, code editor, or MCP chat client.
- Does not bundle `supergateway`, Node.js/Bun, or `cloudflared` inside the Rust binary (users install those on their host or WSL distro, and preflight checks verify them).
- Does not manage Cloudflare Named Tunnel accounts/DNS records in v1 (focuses on Quick Tunnel; custom `cloudflared` flags can be supplied in config).

### Anti-Goals
- No Electron/WebView/Chromium memory overhead.
- No silent swallowing of child process failures, port conflicts, or missing dependencies.
- No leaked orphan processes (`cloudflared`, `supergateway`, or WSL wrapper trees) when stopping or quitting.

---

## 3. Approaches Considered

### Approach A: Single Portable Supervisor *(Selected)*
A single native Rust binary (`cpui` + `cpui-desktop`) runs on the user's desktop OS and directly supervises the target environment:
- In **Native mode** (Windows native, Linux, macOS): spawns and supervises local child processes directly, reads stdout/stderr streams, probes loopback ports/`/healthz`, and runs the built-in Rust OAuth proxy (or configured external proxy).
- In **WSL mode** (available on Windows hosts): discovers installed WSL distros (`wsl.exe -l -q`), runs preflight checks inside the chosen distro (`wsl.exe -d <distro> -- ...`), spawns `supergateway` and `cloudflared` inside WSL while tracking PIDs/process groups cleanly for reliable teardown, and connects over loopback (`127.0.0.1`, supporting both WSL2 mirrored networking and localhost forwarding).

- **Trade-offs:** WSL invocation and process-group teardown logic must be carefully handled inside the supervisor crate, **but** users get a **single zero-install portable executable** with no secondary control daemon to install or keep in sync.

### Approach B: Split Thin GUI + WSL Control Daemon *(Rejected)*
Run an HTTP/WebSocket control daemon inside WSL and make the `cpui` app a thin remote client.
- **Trade-offs:** Adds deployment friction (two binaries/services to version, distribute, and secure) and breaks the "single portable executable" goal.

---

## 4. Architecture & Component Design

### 4.1 Workspace & Crate Layout
Proposed project structure at `/home/dev/tools/supergateway-tray`:
- `Cargo.toml` (Rust edition 2024, `cpui` & `cpui-desktop` from `https://github.com/DEEIX-AI/cpui`, `serde`, `serde_json`, `toml`, `tokio` or lightweight threads + `ureq`/`hyper`/`tiny_http` — left to builder to pick the minimal set without bloating binary size).
- `src/main.rs`: `SingleInstance::acquire` + `cpui::run` (or `run_in_background` when `--minimized` is passed).
- `src/app.rs`: `cpui::App` implementation (tray integration, waker-driven state updates, compact main window UI).
- `src/platform/`:
  - `detect.rs`: OS & WSL distro discovery (`wsl.exe -l -q`), binary/path resolution (`PATH` + common user bins like `~/.local/bin`, `~/.bun/bin`, `~/.cargo/bin`, `%USERPROFILE%\scoop\shims`), and auto-selection heuristics.
  - `preflight.rs`: Real non-mocked dependency & config verification (`supergateway --checkConfig`, runtime version checks, upstream MCP endpoint HTTP probe, port availability check).
- `src/supervisor/`:
  - `process.rs`: Cross-platform process spawning & reliable tree termination (Windows Job Objects / `taskkill`, Unix `setsid` / negative-PID `SIGTERM`→`SIGKILL`, and WSL process-group cleanup via `wsl.exe` wrapper PID/PGID file).
  - `stack.rs`: Coordinates the 3 stack components (`supergateway`, `oauth-proxy`, `cloudflared`), parses `https://*.trycloudflare.com` from `cloudflared` output, monitors `/healthz` & process exits, and streams bounded ring-buffer logs (`VecDeque<LogLine>`).
- `src/oauth/`:
  - `proxy.rs`: Built-in lightweight OAuth 2.1 + PKCE (`S256`) + DCR (RFC 7591) + RFC 9728 / RFC 8414 reverse proxy protecting Supergateway with an auto-generated internal API key and user-visible passcode (persisted with `0600` / user-only ACLs).
- `src/config.rs`:
  - Loads/saves standard OS config path (`dirs` / `XDG_CONFIG_HOME` / `%APPDATA%` → `supergateway-tray/config.toml`), auto-discovering an existing `servers.json` if configured or offering a one-click starter `servers.json` generator.
- `assets/`:
  - Embedded `icon-256.png` / tray icon (`Bitmap::from_png(include_bytes!(...))`).
- `scripts/`:
  - `dev-win-from-wsl.sh`: Watches `src/` & `assets/` in WSL, cross-builds via `cargo xwin build` (or triggers `cargo.exe` on Windows), restarts the previous Windows `.exe` cleanly, and prints build timing.
  - `build-release.sh`: Produces standalone portable binaries (`x86_64-pc-windows-msvc` via `cargo xwin` and `x86_64-unknown-linux-gnu`).

### 4.2 UI & Tray Ergonomics (`cpui` + `cpui-desktop`)
- **System Tray (`cpui_desktop::Tray`):**
  - Tooltip reflects current state: e.g. `Supergateway Tray — Running (trycloudflare)` or `Supergateway Tray — Stopped`.
  - Menu items:
    - `Open Control Window` (opens/focuses main window)
    - `Start Stack` / `Stop Stack` (dynamic label/enabled state)
    - `Copy MCP URL` (enabled only when tunnel URL is ready)
    - `Copy OAuth Passcode` (enabled when OAuth proxy is active)
    - Separator → `Quit` (stops managed stack cleanly, then `app.quit()`)
- **Compact Control Window (`~500×640`):**
  1. **Header Bar:** App icon + `Supergateway Tray`, global status badge (`Stopped` / `Starting` / `Live` / `Degraded`), and primary `Start All` / `Stop All` button.
  2. **Target & Readiness Card:**
     - Target selector (`Auto`, `Windows Native`, `WSL: <distro>` on Windows; `Local Host` on Linux/macOS) + `Config Path` picker/input + `Re-check` button.
     - Compact preflight checklist with real status indicators (`✓` / `✗` / `!`) and expandable error/remediation tooltip/text for each dependency (`supergateway`, `bun/node`, `cloudflared`, `servers.json`, upstream URLs).
  3. **Services Stack (3 compact rows):**
     - `Supergateway` (port, mode, `Start/Stop`)
     - `OAuth 2.1 Proxy` (port, built-in vs external toggle, `Start/Stop`)
     - `Cloudflare Tunnel` (Quick Tunnel, `Start/Stop`)
  4. **Connection Card (visible/active when running):**
     - **MCP URL:** `https://<id>.trycloudflare.com/mcp` + `[Copy]`
     - **OAuth Passcode:** masked by default (`••••••••`) + `[Show]` + `[Copy]` + `[Regenerate]`
  5. **Collapsible Log Drawer:**
     - Tabs (`All` | `Supergateway` | `OAuth` | `Tunnel`), scrollable virtual/bounded list, `[Clear]`, `[Copy Logs]`.

### 4.3 Concurrency & Threading Model
- `cpui` executes `App::ui` and `App::update` on the main GUI thread and sleeps cleanly when idle.
- Background workers (preflight runner, process stdout/stderr readers, OAuth proxy server, health poller) communicate back to `App` via bounded channels and invoke `cpui::Waker::wake()` (`app.waker()`) on state transitions or new log lines so the UI stays responsive with near-zero idle CPU.

### 4.4 Security & Cleanliness Guarantees
- Supergateway and the OAuth proxy bind to `127.0.0.1` only (never `0.0.0.0` unless explicitly overridden by user config).
- When the OAuth proxy is enabled, Supergateway is started with an ephemeral/per-install internal API key (`--apiKeyFile`) so direct local access without OAuth is blocked.
- OAuth state/passcode files use restrictive permissions (`0600` on Unix; user-only directory/file permissions on Windows).
- Passcode is masked in UI by default and never written to plain log files.

### 4.5 Development Hot-Reload & Portable Build Strategy
- **Development loop across WSL → Windows:**
  - Source code lives in WSL (`/home/dev/tools/supergateway-tray`).
  - A dev runner script (`scripts/dev-win-from-wsl.sh`) watches `src/`, `Cargo.toml`, and `assets/` using `inotifywait` / `watchexec` / polling loop, runs `cargo xwin build --target x86_64-pc-windows-msvc` (using `[profile.dev.package."*"] opt-level = 2` per `cpui` recommendations so UI rendering stays smooth), terminates any existing dev `.exe` via `powershell.exe`/`taskkill`, and launches the updated `.exe` in the Windows desktop session (`Start-Process`).
  - Note: Because `cpui` is compiled machine code, this achieves fast **edit → incremental compile → auto-relaunch** (not in-memory state-preserving HMR); persisted `config.toml` and OAuth state files ensure settings survive dev restarts.
- **Portable Deployment:**
  - `cargo xwin build --release --target x86_64-pc-windows-msvc` produces a single standalone `supergateway-tray.exe` (no DLLs needed beyond standard Windows system DLLs; `cpui` renders on CPU with `softbuffer` + Win32).
  - `cargo build --release` on Linux/macOS produces a single standalone `supergateway-tray` binary.

---

## 5. What Is Left to the Builder
- Select exact HTTP/async crate combination for the built-in OAuth proxy & health prober (minimize binary size and compile time—e.g. `tiny_http` / `hyper` + `tokio` or pure `std::net` thread-pool vs `tokio`, verifying compatibility with SSE streaming responses from Supergateway).
- Verify exact `cpui` `0.2.1` + `cpui-desktop` `0.2.1` widget APIs (text input, select/dropdown, scroll/list, clipboard, file dialog, `Tray`, `SingleInstance`) against the `DEEIX-AI/cpui` crate source when scaffolding `Cargo.toml`.
- Implement clean Windows-side `JobObject` (or `CREATE_NEW_PROCESS_GROUP` + `taskkill /T /F`) and WSL-side PGID cleanup so stopping/quitting never leaves stray `cloudflared` or `supergateway` processes.
- Verify `cargo xwin build` cross-compilation of `cpui` + `cpui-desktop` from WSL to `x86_64-pc-windows-msvc` early in Milestone 1.
