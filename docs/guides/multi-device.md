# Multi-Device "Span Agents"

Think of your cloud AI WebUI (**Gemini**, **ChatGPT**, **Claude**, **Kimi**, **DeepSeek**, **Muse**) as the central coordinator that already remembers your preferences, context, and projects across sessions.

Every machine where you install **Span** becomes a dedicated **Span Agent** — a named remote MCP endpoint tied to that physical or virtual host:

- **"Span Laptop"** — your daily coding machine
- **"Span School / Office PC"** — notes, documents, or lab tools
- **"Span Home Server"** — headless Linux host running Docker, GPUs, ffmpeg, or local databases
- **"Span Workstation"** — heavy build or rendering node

When connected inside the same cloud AI account or Custom App/Gem setup, the model knows *which* device owns *which* tools and can orchestrate tasks across them in one conversation.

---

## Best Practices for Connecting Multiple Devices

### 1. Give Each Device Unique Tool Names (`toolPrefix`)

If both your **Laptop** and your **Server** expose tools named `read_file` or `exec`, an AI client with both connectors enabled in the same chat can confuse them or overwrite one with the other.

Set a unique `toolPrefix` in each machine's `servers.json`:

On your **Laptop** (`servers.json`):

```json
{
  "port": 8000,
  "host": "127.0.0.1",
  "outputTransport": "streamableHttp",
  "stateful": true,
  "mcpServers": {
    "device": {
      "path": "/",
      "mcpServers": {
        "files": {
          "command": "npx",
          "args": ["-y", "@modelcontextprotocol/server-filesystem", "/home/alice/projects"],
          "toolPrefix": "laptop_fs_",
          "processSharing": "all"
        }
      }
    }
  }
}
```

On your **Server** (`servers.json`):

```json
{
  "port": 8000,
  "host": "127.0.0.1",
  "outputTransport": "streamableHttp",
  "stateful": true,
  "mcpServers": {
    "device": {
      "path": "/",
      "mcpServers": {
        "commander": {
          "command": "npx",
          "args": ["-y", "@wonderwhy-er/desktop-commander"],
          "toolPrefix": "srv_cmd_",
          "processSharing": "all"
        }
      }
    }
  }
}
```

Now the AI unambiguously sees `laptop_fs_read_file` vs `srv_cmd_execute_command`.

---

### 2. Use Named Tunnels for Permanent Device URLs

Cloudflare Quick Tunnels (`*.trycloudflare.com`) generate a new random domain on every `span start` and can hit temporary `HTTP 429` rate limits if cycled rapidly across several devices.

For a multi-device setup you keep connected long-term:

1. Create one Cloudflare Named Tunnel per device (e.g. `laptop.yourdomain.com`, `server.yourdomain.com`, `lab.yourdomain.com`) pointing to `http://127.0.0.1:8000`.
2. Save each device's tunnel token to a `0600` file and reference it in that device's `config.toml`:
   ```toml
   supergateway_port = 8000
   tunnel_provider = "cloudflared"
   tunnel_token_file = "/home/alice/.config/span/tunnel.token"
   tunnel_hostname = "laptop.yourdomain.com"
   ```
3. Register each permanent URL (`https://laptop.yourdomain.com/mcp`, `https://server.yourdomain.com/mcp`) once in your cloud AI platform.

---

### 3. Scope Permissions Differently Per Device

Not every Span Agent should have full shell access:

- **Shared / School / Work PC:** Expose only specific read-only project directories with `@modelcontextprotocol/server-filesystem` or `tools` allowlists in `supergateway`.
- **Personal Laptop / Dev Server:** Enable richer coding/terminal tools plus `--apiKeyFile` (or Cloudflare Access on a Named Tunnel) so only your authenticated clients can call them.
