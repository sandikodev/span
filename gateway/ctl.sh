#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RUN_DIR="$DIR/run"
LOG_DIR="$DIR/logs"
CONFIG="${GATEWAY_CONFIG:-$DIR/servers.json}"
KEY_FILE="${GATEWAY_KEY_FILE:-$DIR/.api-key}"
PORT="${GATEWAY_PORT:-8000}"
HOST="${GATEWAY_HOST:-127.0.0.1}"

NODE_BIN="${NODE_BIN:-$(command -v node || true)}"
NPX_BIN="${NPX_BIN:-$(command -v npx || true)}"
BUN_BIN="${BUN_BIN:-$(command -v bun || true)}"
BUNX_BIN="${BUNX_BIN:-$(command -v bunx || true)}"
CLOUDFLARED_BIN="${CLOUDFLARED_BIN:-$(command -v cloudflared || true)}"
SUPERGATEWAY_BIN="${SUPERGATEWAY_BIN:-$(command -v supergateway || true)}"
SUPERGATEWAY_JS="${SUPERGATEWAY_JS:-}"

SG_PID_FILE="$RUN_DIR/supergateway.pid"
CF_PID_FILE="$RUN_DIR/cloudflared.pid"
URL_FILE="$RUN_DIR/tunnel-url.txt"
SG_LOG="$LOG_DIR/supergateway.log"
CF_LOG="$LOG_DIR/cloudflared.log"
AUDIT_LOG="$LOG_DIR/host-audit.jsonl"

mkdir -p "$RUN_DIR" "$LOG_DIR"

run_supergateway() {
  if [[ -n "$SUPERGATEWAY_JS" && -n "$NODE_BIN" ]]; then
    "$NODE_BIN" "$SUPERGATEWAY_JS" "$@"
  elif [[ -n "$SUPERGATEWAY_BIN" ]]; then
    "$SUPERGATEWAY_BIN" "$@"
  elif [[ -n "$NPX_BIN" ]]; then
    "$NPX_BIN" -y supergateway "$@"
  elif [[ -n "$BUNX_BIN" ]]; then
    "$BUNX_BIN" supergateway "$@"
  else
    echo "error: need supergateway, npx, bunx, or SUPERGATEWAY_JS+node in PATH" >&2
    exit 1
  fi
}

is_alive() {
  local pid_file="$1"
  [[ -f "$pid_file" ]] || return 1
  local pid
  pid="$(cat "$pid_file" 2>/dev/null || true)"
  [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null
}

wait_http() {
  local url="$1"
  local tries="${2:-40}"
  local i
  for ((i = 1; i <= tries; i++)); do
    if curl -fsS -o /dev/null "$url" 2>/dev/null; then
      return 0
    fi
    sleep 0.25
  done
  return 1
}

cmd_keygen() {
  local force="${1:-}"
  if [[ -f "$KEY_FILE" && "$force" != "--force" ]]; then
    echo "api-key already exists at $KEY_FILE (pass --force to rotate)"
    chmod 600 "$KEY_FILE"
    return 0
  fi
  umask 077
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -hex 32 > "$KEY_FILE"
  elif [[ -n "$NODE_BIN" ]]; then
    "$NODE_BIN" -e 'process.stdout.write(require("crypto").randomBytes(32).toString("hex") + "\n")' > "$KEY_FILE"
  else
    echo "error: need openssl or node to generate random API key" >&2
    exit 1
  fi
  chmod 600 "$KEY_FILE"
  echo "generated 256-bit API key at $KEY_FILE (mode 0600)"
}

cmd_check() {
  if [[ ! -f "$KEY_FILE" ]]; then
    cmd_keygen
  fi
  (
    cd "$DIR"
    echo "checking $CONFIG ..."
    run_supergateway --config "$CONFIG" --checkConfig
    if [[ -f "$DIR/servers.oauth.example.json" ]]; then
      echo "checking $DIR/servers.oauth.example.json ..."
      run_supergateway --config "$DIR/servers.oauth.example.json" --checkConfig
    fi
  )
}

cmd_start() {
  local with_tunnel="${ENABLE_TUNNEL:-0}"
  if [[ "${1:-}" == "--tunnel" ]]; then
    with_tunnel=1
  fi

  if [[ ! -f "$KEY_FILE" ]]; then
    cmd_keygen
  fi

  if is_alive "$SG_PID_FILE"; then
    echo "supergateway already running (pid $(cat "$SG_PID_FILE"))"
  else
    : > "$SG_LOG"
    (
      cd "$DIR"
      if [[ -n "$SUPERGATEWAY_JS" && -n "$NODE_BIN" ]]; then
        nohup "$NODE_BIN" "$SUPERGATEWAY_JS" --config "$CONFIG" --host "$HOST" --port "$PORT" </dev/null >> "$SG_LOG" 2>&1 &
      elif [[ -n "$SUPERGATEWAY_BIN" ]]; then
        nohup "$SUPERGATEWAY_BIN" --config "$CONFIG" --host "$HOST" --port "$PORT" </dev/null >> "$SG_LOG" 2>&1 &
      elif [[ -n "$NPX_BIN" ]]; then
        nohup "$NPX_BIN" -y supergateway --config "$CONFIG" --host "$HOST" --port "$PORT" </dev/null >> "$SG_LOG" 2>&1 &
      else
        nohup "$BUNX_BIN" supergateway --config "$CONFIG" --host "$HOST" --port "$PORT" </dev/null >> "$SG_LOG" 2>&1 &
      fi
      echo $! > "$SG_PID_FILE"
    )
    if ! wait_http "http://${HOST}:${PORT}/healthz" 60; then
      echo "error: supergateway failed health check on http://${HOST}:${PORT}/healthz" >&2
      tail -n 30 "$SG_LOG" >&2 || true
      exit 1
    fi
    echo "supergateway listening on http://${HOST}:${PORT}/mcp (pid $(cat "$SG_PID_FILE"))"
  fi

  if [[ "$with_tunnel" == "1" ]]; then
    if [[ -z "$CLOUDFLARED_BIN" ]]; then
      echo "error: cloudflared not found in PATH" >&2
      return 1
    fi
    if is_alive "$CF_PID_FILE"; then
      echo "cloudflared already running (pid $(cat "$CF_PID_FILE"))"
    else
      : > "$CF_LOG"
      rm -f "$URL_FILE"
      nohup "$CLOUDFLARED_BIN" tunnel --no-autoupdate --url "http://${HOST}:${PORT}" </dev/null >> "$CF_LOG" 2>&1 &
      local cf_pid=$!
      disown "$cf_pid" 2>/dev/null || true
      echo "$cf_pid" > "$CF_PID_FILE"
      local i url="" registered=""
      for ((i = 1; i <= 60; i++)); do
        url="$(grep -Eo 'https://[a-z0-9-]+\.trycloudflare\.com' "$CF_LOG" | grep -v '^https://api\.trycloudflare\.com$' | head -n1 || true)"
        registered="$(grep -F 'Registered tunnel connection' "$CF_LOG" | head -n1 || true)"
        if [[ -n "$url" && -n "$registered" ]]; then
          echo "${url}/mcp" > "$URL_FILE"
          break
        fi
        if ! kill -0 "$cf_pid" 2>/dev/null; then
          break
        fi
        sleep 0.25
      done
      if [[ -n "$url" ]] && is_alive "$CF_PID_FILE"; then
        echo "${url}/mcp" > "$URL_FILE"
        echo "cloudflared tunnel ready: ${url}/mcp"
      else
        rm -f "$CF_PID_FILE"
        echo "error: cloudflared failed to start; see $CF_LOG (Quick Tunnel may be rate-limited HTTP 429 — wait ~60s or use a Named Tunnel)" >&2
        tail -n 20 "$CF_LOG" >&2 || true
        return 1
      fi
    fi
  fi
}

cmd_stop() {
  local name pid_file pid
  for name in cloudflared supergateway; do
    pid_file="$RUN_DIR/${name}.pid"
    if is_alive "$pid_file"; then
      pid="$(cat "$pid_file")"
      kill -TERM "$pid" 2>/dev/null || true
      local i
      for ((i = 1; i <= 20; i++)); do
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.1
      done
      kill -0 "$pid" 2>/dev/null && kill -KILL "$pid" 2>/dev/null || true
      echo "stopped $name (pid $pid)"
    else
      echo "$name not running"
    fi
    rm -f "$pid_file"
  done
  rm -f "$URL_FILE"
}

cmd_status() {
  if is_alive "$SG_PID_FILE"; then
    local health="down"
    curl -fsS -o /dev/null "http://${HOST}:${PORT}/healthz" 2>/dev/null && health="ok"
    echo "supergateway : running (pid $(cat "$SG_PID_FILE"), http://${HOST}:${PORT}/mcp, health=$health)"
  else
    echo "supergateway : stopped"
  fi
  if is_alive "$CF_PID_FILE"; then
    local url="(pending)"
    [[ -f "$URL_FILE" ]] && url="$(cat "$URL_FILE")"
    echo "cloudflared  : running (pid $(cat "$CF_PID_FILE"), $url)"
  else
    echo "cloudflared  : stopped"
  fi
  echo "apiKeyFile   : $KEY_FILE ($( [[ -f "$KEY_FILE" ]] && stat -c '%a' "$KEY_FILE" 2>/dev/null || echo 'present' ))"
  echo "auditLog     : $AUDIT_LOG ($( [[ -f "$AUDIT_LOG" ]] && wc -l < "$AUDIT_LOG" || echo 0 ) lines)"
}

cmd_logs() {
  echo "=== $SG_LOG ==="
  tail -n "${1:-40}" "$SG_LOG" 2>/dev/null || echo "(no supergateway log)"
  if [[ -f "$CF_LOG" ]]; then
    echo "=== $CF_LOG ==="
    tail -n "${1:-20}" "$CF_LOG" 2>/dev/null || true
  fi
}

cmd_audit() {
  if [[ ! -f "$AUDIT_LOG" ]]; then
    echo "(no audit events recorded yet at $AUDIT_LOG)"
    return 0
  fi
  tail -n "${1:-25}" "$AUDIT_LOG"
}

cmd_smoke() {
  local key runner="${BUN_BIN:-$NODE_BIN}"
  if [[ ! -f "$KEY_FILE" ]]; then
    echo "error: missing $KEY_FILE; run $0 keygen first" >&2
    exit 1
  fi
  if [[ -z "$runner" ]]; then
    echo "error: need bun or node to run smoke client" >&2
    exit 1
  fi
  key="$(tr -d '\r\n' < "$KEY_FILE")"

  local unauth_code
  unauth_code="$(curl -sS -o /dev/null -w '%{http_code}' -X POST "http://${HOST}:${PORT}/mcp" \
    -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"smoke","version":"1.0"}}}')"
  echo "unauth POST /mcp -> HTTP $unauth_code (expected 401)"
  [[ "$unauth_code" == "401" ]]

  GATEWAY_URL="http://${HOST}:${PORT}/mcp" GATEWAY_KEY="$key" "$runner" -e '
    const url = process.env.GATEWAY_URL;
    const key = process.env.GATEWAY_KEY;
    const headers = (sid) => ({
      "Content-Type": "application/json",
      "Accept": "application/json, text/event-stream",
      "Authorization": `Bearer ${key}`,
      ...(sid ? { "mcp-session-id": sid } : {})
    });

    function parsePayload(raw) {
      const dataLines = raw.split("\n").filter(l => l.startsWith("data:")).map(l => l.slice(5).trim());
      return dataLines.length ? JSON.parse(dataLines[dataLines.length - 1]) : JSON.parse(raw);
    }

    (async () => {
      const initRes = await fetch(url, {
        method: "POST",
        headers: headers(),
        body: JSON.stringify({
          jsonrpc: "2.0", id: 1, method: "initialize",
          params: { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "smoke", version: "1.0" } }
        })
      });
      if (!initRes.ok) throw new Error(`initialize HTTP ${initRes.status}`);
      const sid = initRes.headers.get("mcp-session-id") || undefined;

      await fetch(url, {
        method: "POST",
        headers: headers(sid),
        body: JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" })
      });

      const listRes = await fetch(url, {
        method: "POST",
        headers: headers(sid),
        body: JSON.stringify({ jsonrpc: "2.0", id: 2, method: "tools/list" })
      });
      const listJson = parsePayload(await listRes.text());
      const toolNames = (listJson.result?.tools ?? []).map((t) => t.name);
      console.log("auth tools/list -> HTTP", listRes.status, "count:", toolNames.length);
      console.log("host tools:", toolNames.filter(n => n.startsWith("host_")));

      const sysRes = await fetch(url, {
        method: "POST",
        headers: headers(sid),
        body: JSON.stringify({ jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "host_system_info", arguments: {} } })
      });
      const sysJson = parsePayload(await sysRes.text());
      const sysInfo = JSON.parse(sysJson.result.content[0].text);
      console.log("host_system_info ->", { hostname: sysInfo.hostname, profile: sysInfo.profile, roots: sysInfo.workspaceRoots });

      const blockRes = await fetch(url, {
        method: "POST",
        headers: headers(sid),
        body: JSON.stringify({ jsonrpc: "2.0", id: 4, method: "tools/call", params: { name: "host_read_file", arguments: { filePath: "/etc/passwd" } } })
      });
      const blockJson = parsePayload(await blockRes.text());
      console.log("confinement (/etc/passwd) -> isError:", Boolean(blockJson.result?.isError), "| msg:", blockJson.result?.content?.[0]?.text);
      if (!blockJson.result?.isError || !String(blockJson.result?.content?.[0]?.text).includes("outside allowed workspace roots")) {
        throw new Error("expected workspace confinement error on /etc/passwd");
      }

      const execRes = await fetch(url, {
        method: "POST",
        headers: headers(sid),
        body: JSON.stringify({ jsonrpc: "2.0", id: 5, method: "tools/call", params: { name: "host_exec", arguments: { command: "pwd" } } })
      });
      const execJson = parsePayload(await execRes.text());
      console.log("host_exec (pwd) ->", JSON.parse(execJson.result.content[0].text));
    })().catch((err) => { console.error(err); process.exit(1); });
  '

  if [[ -f "$URL_FILE" ]]; then
    local pub_url pub_unauth pub_init
    pub_url="$(tr -d '\r\n' < "$URL_FILE")"
    pub_unauth="$(curl -sS -o /dev/null -w '%{http_code}' -X POST "$pub_url" \
      -H 'Content-Type: application/json' \
      -H 'Accept: application/json, text/event-stream' \
      -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"pub-smoke","version":"1.0"}}}')"
    echo "public unauth POST $pub_url -> HTTP $pub_unauth (expected 401)"
    [[ "$pub_unauth" == "401" ]]

    pub_init="$(curl -sS -o /dev/null -w '%{http_code}' -X POST "$pub_url" \
      -H 'Content-Type: application/json' \
      -H 'Accept: application/json, text/event-stream' \
      -H "Authorization: Bearer $key" \
      -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"pub-smoke","version":"1.0"}}}')"
    echo "public auth POST $pub_url -> HTTP $pub_init (expected 200)"
    [[ "$pub_init" == "200" ]]
  fi
}

cmd_up() {
  trap 'cmd_stop' EXIT INT TERM
  cmd_start "$@"
  while is_alive "$SG_PID_FILE"; do
    if [[ -f "$CF_PID_FILE" ]] && ! is_alive "$CF_PID_FILE"; then
      echo "error: cloudflared exited unexpectedly" >&2
      return 1
    fi
    sleep 2
  done
}

case "${1:-}" in
  keygen) shift; cmd_keygen "$@" ;;
  check) shift; cmd_check "$@" ;;
  start) shift; cmd_start "$@" ;;
  up) shift; cmd_up "$@" ;;
  stop) shift; cmd_stop "$@" ;;
  status) shift; cmd_status "$@" ;;
  logs) shift; cmd_logs "$@" ;;
  audit) shift; cmd_audit "$@" ;;
  smoke) shift; cmd_smoke "$@" ;;
  *)
    echo "Usage: $(basename "$0") {keygen|check|start [--tunnel]|up [--tunnel]|stop|status|logs [N]|audit [N]|smoke}" >&2
    exit 1
    ;;
esac
