# Recommended MCP Servers

Span **bridges** MCP servers; it does not prescribe which capabilities you expose. Rather than writing fragile custom shell scripts from scratch, pair Span with mature, actively maintained community MCP servers matching your OS and workflow.

---

## Curated Community Servers

| Domain | Server | Transport Command (`servers.json`) | Notes |
| :--- | :--- | :--- | :--- |
| **Scoped Filesystem** | `@modelcontextprotocol/server-filesystem` | `"command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "/path/to/dir"]` | Official MCP reference server; strictly limits read/write access to listed directories. |
| **Full Host & Terminal** | DesktopCommanderMCP (`@wonderwhy-er/desktop-commander`) | `"command": "npx", "args": ["-y", "@wonderwhy-er/desktop-commander"]` | Cross-platform interactive shell, file editing, search, and process management across Windows/macOS/Linux. |
| **Browser Automation** | Playwright MCP (`@playwright/mcp`) | `"command": "npx", "args": ["-y", "@playwright/mcp"]` | Maintained by Microsoft; deterministic accessibility-tree web automation. |
| **Git Operations** | `mcp-server-git` | `"command": "uvx", "args": ["mcp-server-git", "--repository", "/path/to/repo"]` | Structured status, diff, log, and commit tools without raw shell strings. |
| **GitHub API** | GitHub MCP Server | Official Docker or Go binary | Issues, PRs, Actions status, and repo inspection via scoped PAT. |
| **Fetch & Docs** | `mcp-server-fetch` | `"command": "uvx", "args": ["mcp-server-fetch"]` | Lightweight web/Markdown fetching from inside your private network. |

---

## Example Multi-Server `servers.json`

Combine multiple tools under one endpoint (`/mcp`) with clean prefixes (`toolPrefix`) and shared long-lived processes (`processSharing: "all"`):

```json
{
  "port": 8000,
  "host": "127.0.0.1",
  "outputTransport": "streamableHttp",
  "stateful": true,
  "healthEndpoint": ["/healthz"],
  "mcpServers": {
    "workstation": {
      "path": "/",
      "mcpServers": {
        "files": {
          "command": "npx",
          "args": ["-y", "@modelcontextprotocol/server-filesystem", "/home/alice/code"],
          "toolPrefix": "fs_",
          "processSharing": "all"
        },
        "git": {
          "command": "uvx",
          "args": ["mcp-server-git"],
          "toolPrefix": "git_",
          "processSharing": "sequential"
        }
      }
    }
  }
}
```

Always validate your edits before starting Span:

```bash
span doctor
```
