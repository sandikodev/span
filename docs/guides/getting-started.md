# Getting Started

Get **Span** installed on your machine and expose your first MCP server in a few minutes.

## 1. Install Span

### Windows

- **Installer (recommended for desktop):** Download `span-0.1.0-x86_64.msi` from [GitHub Releases](https://github.com/sandikodev/span/releases/latest) and run the setup wizard. It installs `span.exe`, `span-gui.exe`, Add/Remove Programs entries, and the bundled `runtimes/` directory (`Node 22.21.0`, `supergateway 4.4.0`, `cloudflared 2026.12.0`).
- **Portable archive:** Download `span-0.1.0-windows-x86_64.zip`, extract anywhere, and add its root folder to `PATH`. No admin rights required.

### Linux (and WSL2)

- **Portable tarball with bundled runtimes (works on any distro):**
  ```bash
  curl -fsSL -O https://github.com/sandikodev/span/releases/latest/download/span-0.1.0-linux-x86_64.tar.gz
  tar -xzf span-0.1.0-linux-x86_64.tar.gz
  ```
  Keep `span`, `span-gui`, and `runtimes/` together in the extracted directory (or symlink `span` into `~/.local/bin/span`).
- **Debian / Ubuntu `.deb` (binaries only):**
  ```bash
  curl -fsSL -O https://github.com/sandikodev/span/releases/latest/download/span_0.1.0-1_amd64.deb
  sudo apt install ./span_0.1.0-1_amd64.deb
  ```
  Note: the `.deb` expects `node` (≥ 20) or `bun`, `supergateway`, and `cloudflared` on your `PATH`.

### Build from Source (macOS / Linux / Windows)

Requires Rust 1.89+ plus system `node`/`bun`, `supergateway`, and `cloudflared`:

```bash
git clone https://github.com/sandikodev/span.git
cd span
cargo install --path . --locked          # CLI + Desktop GUI
# or headless servers without display libraries:
cargo install --path . --locked --no-default-features
```

### Verify Release Checksums

Every release ships `SHA256SUMS`:

```bash
curl -fsSL -O https://github.com/sandikodev/span/releases/latest/download/SHA256SUMS
sha256sum --ignore-missing -c SHA256SUMS
```

---

## 2. Initialize Configuration

```bash
span config init
```

This writes:
- `config.toml` — Span's supervisor & tunnel configuration
- `servers.json` — standard `supergateway` MCP server list (starts with a safe demo filesystem entry)

Edit `servers.json` to add the community MCP servers you want this device to expose. See [Recommended MCP Servers](./mcp-servers.md).

---

## 3. Check Readiness & Start

```bash
span doctor
```

Make sure all required checks (`JS Runtime`, `supergateway`, `cloudflared`, `servers.json`, `Port 8000`) pass (`bundled` or `system` source). Then run:

```bash
span start
```

Span starts `supergateway` + your tunnel in the background and prints your public HTTPS endpoint:

```text
https://<your-tunnel-host>/mcp
```

Use `span status` anytime to inspect PIDs, tunnel URL, and health, `span logs -f` to follow output, and `span stop` to cleanly shut down all child processes.
