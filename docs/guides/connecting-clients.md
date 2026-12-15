# Connecting AI Clients

Every Span instance exposes `https://<tunnel-host>/mcp` (Streamable HTTP) straight from native `supergateway`. Authentication depends solely on how you configure `supergateway` or your tunnel provider — Span adds no custom auth wrapper of its own.

---

## Authentication Matrix

| Mode | How to Enable | Recommended For |
| :--- | :--- | :--- |
| **API Key (`--apiKeyFile`)** | Create a `0600` key file and add `supergateway_extra_args = ["--apiKeyFile", "/path/to/keys.txt"]` in `config.toml` | Gemini Custom App (Bearer/header), Claude Code, Cursor, Antigravity, OpenCode, `curl` |
| **Provider Access / OIDC (`jwt`)** | Use a Cloudflare Named Tunnel with Cloudflare Access or an external OIDC IdP (`jwt` block in `servers.json`) | Multi-user teams and OAuth-requiring web connectors (ChatGPT Developer Mode) |
| **Unauthenticated Quick Tunnel** | Default `span start` with empty `supergateway_extra_args` | Short local experiments only — treat the random URL like a secret password (`span doctor` will warn loudly) |

---

## Client Recipes

### Gemini (`gemini.google.com`)

1. Open Custom Apps / Connected Apps settings in Gemini.
2. Add a new MCP endpoint using your device's URL (`https://<tunnel-host>/mcp`).
3. Prefer configuring `--apiKeyFile` in `config.toml` and pasting your Bearer key / `X-API-Key` header in Gemini if your plan/connector supports API keys; otherwise protect a Named Tunnel with provider-side OAuth/Access.
4. Tip: Pair the connection with a **Gem** containing instructions describing what lives on that specific device (e.g. *"Use `laptop_*` tools for React repos under ~/workspace; use `server_*` tools for Docker logs"*).

### ChatGPT (`chatgpt.com` Connectors / Developer Mode)

1. Go to **Settings → Connectors → Create** (with Developer Mode enabled).
2. Enter your endpoint `https://<tunnel-host>/mcp`.
3. ChatGPT's web connector accepts **No authentication** (only safe for temporary quick experiments or read-only demos) or **OAuth 2.1**. Because upstream `supergateway` verifies JWTs as a Resource Server (`jwt` config) rather than acting as an OAuth Authorization Server, use a Named Tunnel fronted by an external OIDC provider (such as Pocket ID or Cloudflare Access) when you need OAuth login. See the `standalone` branch (`gateway/servers.oauth.example.json`) for a concrete template.

### Local Desktop & CLI Agents (Claude Desktop, Cursor, OpenCode, Codex)

You can connect over HTTPS using `supergateway` in remote-to-stdio bridge mode (forwarding your API key via `--oauth2Bearer`), or point native Streamable HTTP clients directly to `https://<tunnel-host>/mcp` with `Authorization: Bearer <key>`:

```json
{
  "mcpServers": {
    "span-server": {
      "command": "npx",
      "args": [
        "-y",
        "supergateway",
        "--streamableHttp",
        "https://server.yourdomain.com/mcp",
        "--oauth2Bearer",
        "YOUR_API_KEY"
      ]
    }
  }
}
```
