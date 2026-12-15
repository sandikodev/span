import { execFile, spawn } from 'node:child_process'
import { promises as fs } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { promisify } from 'node:util'
import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js'
import { z } from 'zod'
import { appendAuditEvent } from './audit.js'
import {
  DEFAULT_WORKSPACE_ROOT,
  parseProfile,
  parseWorkspaceRoots,
  resolveControlledPath,
  type HostProfile,
} from './policy.js'

const execFileAsync = promisify(execFile)
const MAX_OUTPUT_BYTES = 40_000

const HARNESS_BINS = [
  'claude',
  'codex',
  'agy',
  'opencode',
  'hermes',
  'bun',
  'node',
  'python3',
  'uv',
  'cargo',
  'docker',
  'gh',
  'tmux',
  'cloudflared',
] as const

export interface HostMcpOptions {
  profile?: HostProfile
  workspaceRoots?: string[]
  auditLogPath?: string
  defaultCwd?: string
}

function truncateOutput(text: string): string {
  if (Buffer.byteLength(text, 'utf8') <= MAX_OUTPUT_BYTES) return text
  const slice = Buffer.from(text, 'utf8')
    .subarray(0, MAX_OUTPUT_BYTES)
    .toString('utf8')
  return `${slice}\n... [truncated after ${MAX_OUTPUT_BYTES} bytes]`
}

function textResult(text: string, isError = false) {
  return {
    content: [{ type: 'text' as const, text }],
    ...(isError ? { isError: true } : {}),
  }
}

async function runSimple(
  cmd: string,
  args: string[],
  timeout = 5000,
): Promise<string> {
  try {
    const { stdout } = await execFileAsync(cmd, args, {
      timeout,
      maxBuffer: 1024 * 1024,
    })
    return stdout.trim()
  } catch {
    return ''
  }
}

async function runShell(command: string, cwd: string, timeoutMs: number) {
  return new Promise<{
    exitCode: number | null
    timedOut: boolean
    stdout: string
    stderr: string
  }>((resolve) => {
    const home = process.env.HOME ?? os.homedir()
    const child = spawn('bash', ['-lc', command], {
      cwd,
      env: {
        ...process.env,
        PATH: `${home}/.local/bin:${home}/.bun/bin:${process.env.PATH ?? '/usr/local/bin:/usr/bin:/bin'}`,
      },
      stdio: ['ignore', 'pipe', 'pipe'],
    })

    let stdout = ''
    let stderr = ''
    let timedOut = false
    const timer = setTimeout(() => {
      timedOut = true
      child.kill('SIGTERM')
      setTimeout(() => child.kill('SIGKILL'), 2000).unref()
    }, timeoutMs)

    child.stdout.on('data', (chunk: Buffer) => {
      if (stdout.length < MAX_OUTPUT_BYTES * 2) stdout += chunk.toString('utf8')
    })
    child.stderr.on('data', (chunk: Buffer) => {
      if (stderr.length < MAX_OUTPUT_BYTES * 2) stderr += chunk.toString('utf8')
    })

    child.on('error', (err) => {
      clearTimeout(timer)
      resolve({ exitCode: 1, timedOut: false, stdout: '', stderr: err.message })
    })
    child.on('close', (code) => {
      clearTimeout(timer)
      resolve({
        exitCode: code,
        timedOut,
        stdout: truncateOutput(stdout.trimEnd()),
        stderr: truncateOutput(stderr.trimEnd()),
      })
    })
  })
}

async function probeToolsAndTmux() {
  const [tmuxOut, ...bins] = await Promise.all([
    runSimple('tmux', ['list-sessions']),
    ...HARNESS_BINS.map(async (name) => {
      const res = await runShell(`command -v ${name} || true`, os.homedir(), 3000)
      return [name, res.stdout.trim() || null] as const
    }),
  ])
  return {
    tmuxSessions: tmuxOut ? tmuxOut.split('\n') : [],
    tools: Object.fromEntries(bins),
  }
}

export function createHostMcpServer(opts: HostMcpOptions = {}) {
  const profile = opts.profile ?? parseProfile(process.env.HOST_MCP_PROFILE)
  const defaultCwd = opts.defaultCwd ?? DEFAULT_WORKSPACE_ROOT
  const workspaceRoots =
    opts.workspaceRoots ??
    parseWorkspaceRoots(process.env.HOST_MCP_WORKSPACE_ROOTS, defaultCwd)
  const auditLogPath = opts.auditLogPath ?? process.env.HOST_MCP_AUDIT_LOG

  const registeredTools: string[] = []
  const server = new McpServer({ name: 'host-mcp', version: '0.2.0' })

  const track = (name: string) => {
    registeredTools.push(name)
    return name
  }

  const recordAudit = (
    tool: string,
    t0: number,
    target: string,
    ok: boolean,
    extra: { exitCode?: number | null; error?: string } = {},
  ) =>
    appendAuditEvent(auditLogPath, {
      ts: new Date().toISOString(),
      tool,
      profile,
      target,
      durationMs: Date.now() - t0,
      ok,
      ...extra,
    })

  server.registerTool(
    track('system_info'),
    {
      description:
        'Collect read-only Linux host fingerprint: OS, kernel, CPU, RAM, disk, active user/home, detected CLI tools/agentic harnesses, active capability profile, and tmux sessions.',
      annotations: { readOnlyHint: true, idempotentHint: true },
    },
    async () => {
      const [uname, osPretty, freeOut, dfOut, probe] = await Promise.all([
        runSimple('uname', ['-a']),
        runSimple('bash', [
          '-lc',
          '. /etc/os-release 2>/dev/null && printf "%s" "${PRETTY_NAME:-unknown}"',
        ]),
        runSimple('free', ['-h']),
        runSimple('df', ['-h', '/', os.homedir()]),
        probeToolsAndTmux(),
      ])
      const cpus = os.cpus()
      return textResult(
        JSON.stringify(
          {
            hostname: os.hostname(),
            platform: os.platform(),
            arch: os.arch(),
            osPretty: osPretty || undefined,
            kernel: uname || os.release(),
            user: os.userInfo().username,
            home: os.homedir(),
            profile,
            workspaceRoots: profile === 'workspace' ? workspaceRoots : undefined,
            defaultCwd,
            uptimeHours: Number((os.uptime() / 3600).toFixed(2)),
            cpu: { model: cpus[0]?.model ?? 'unknown', cores: cpus.length },
            memoryBytes: { total: os.totalmem(), free: os.freemem() },
            freeHuman: freeOut,
            diskHuman: dfOut,
            tmuxSessions: probe.tmuxSessions,
            tools: probe.tools,
          },
          null,
          2,
        ),
      )
    },
  )

  server.registerTool(
    track('harness_status'),
    {
      description:
        'Inspect installed agentic harnesses (claude, codex, agy, opencode, hermes) and active tmux sessions/panes on this host.',
      annotations: { readOnlyHint: true, idempotentHint: true },
    },
    async () => {
      const [probe, panes] = await Promise.all([
        probeToolsAndTmux(),
        runShell(
          'tmux list-panes -a -F "#{session_name}:#{window_index}.#{pane_index} | pid=#{pane_pid} | cmd=#{pane_current_command} | path=#{pane_current_path} | active=#{pane_active}" 2>&1 || true',
          os.homedir(),
          5000,
        ),
      ])
      return textResult(
        JSON.stringify(
          {
            profile,
            tools: probe.tools,
            tmuxSessions: probe.tmuxSessions,
            tmuxPanes: panes.stdout ? panes.stdout.split('\n') : [],
          },
          null,
          2,
        ),
      )
    },
  )

  server.registerTool(
    track('read_file'),
    {
      description: 'Read UTF-8 text from a file with 1-based line range bounds.',
      inputSchema: {
        filePath: z.string().min(1).describe('File path (relative paths resolve from default workspace)'),
        startLine: z.number().int().min(1).optional().describe('1-based starting line (default 1)'),
        maxLines: z.number().int().min(1).max(800).optional().describe('Max lines to return (default 200, max 800)'),
      },
      annotations: { readOnlyHint: true, idempotentHint: true },
    },
    async ({ filePath, startLine = 1, maxLines = 200 }) => {
      const t0 = Date.now()
      try {
        const resolved = await resolveControlledPath(filePath, profile, workspaceRoots, defaultCwd)
        const raw = await fs.readFile(resolved, 'utf8')
        const lines = raw.split(/\r?\n/)
        const startIdx = Math.max(0, startLine - 1)
        const slice = lines.slice(startIdx, startIdx + maxLines)
        const formatted = slice.map((line, i) => `${startIdx + i + 1}: ${line}`).join('\n')
        await recordAudit('read_file', t0, resolved, true)
        return textResult(
          truncateOutput(
            `File: ${resolved} (lines ${startIdx + 1}-${startIdx + slice.length} of ${lines.length})\n${formatted}`,
          ),
        )
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err)
        await recordAudit('read_file', t0, filePath, false, { error: msg })
        return textResult(msg, true)
      }
    },
  )

  server.registerTool(
    track('list_dir'),
    {
      description: 'List directory contents (name, type, size, mtime) on this Linux host.',
      inputSchema: {
        dirPath: z.string().optional().describe(`Directory path (defaults to ${defaultCwd})`),
      },
      annotations: { readOnlyHint: true, idempotentHint: true },
    },
    async ({ dirPath }) => {
      const resolved = await resolveControlledPath(
        dirPath || defaultCwd,
        profile,
        workspaceRoots,
        defaultCwd,
      )
      const entries = await fs.readdir(resolved, { withFileTypes: true })
      const items = await Promise.all(
        entries.slice(0, 300).map(async (entry) => {
          const st = await fs.lstat(path.join(resolved, entry.name)).catch(() => null)
          return {
            name: entry.name,
            type: entry.isDirectory() ? 'dir' : entry.isSymbolicLink() ? 'symlink' : 'file',
            size: st?.size ?? null,
            mtime: st ? st.mtime.toISOString() : null,
          }
        }),
      )
      return textResult(JSON.stringify({ path: resolved, count: entries.length, items }, null, 2))
    },
  )

  server.registerTool(
    track('tmux_list'),
    {
      description: 'List active tmux sessions, windows, and panes (read-only).',
      annotations: { readOnlyHint: true, idempotentHint: true },
    },
    async () => {
      const res = await runShell(
        'tmux list-panes -a -F "#{session_name}:#{window_index}.#{pane_index} | pid=#{pane_pid} | cmd=#{pane_current_command} | path=#{pane_current_path} | active=#{pane_active}" 2>&1 || true',
        os.homedir(),
        5000,
      )
      return textResult(res.stdout || 'No active tmux server/panes.')
    },
  )

  server.registerTool(
    track('tmux_capture'),
    {
      description:
        'Read-only capture of recent terminal output from a tmux pane without sending any keystrokes.',
      inputSchema: {
        target: z.string().min(1).describe('tmux target pane (e.g. "0:0.0" or "mysession:1.0")'),
        lines: z.number().int().min(10).max(500).optional().describe('History lines to capture (default 120)'),
      },
      annotations: { readOnlyHint: true, idempotentHint: true },
    },
    async ({ target, lines = 120 }) => {
      const res = await new Promise<{ stdout: string; stderr: string; exitCode: number }>((resolve) => {
        execFile('tmux', ['capture-pane', '-p', '-t', target, '-S', `-${lines}`], { timeout: 5000 }, (err, out, er) => {
          resolve({ stdout: out ?? '', stderr: er ?? (err ? err.message : ''), exitCode: err ? 1 : 0 })
        })
      })
      if (res.exitCode !== 0) return textResult(res.stderr || 'tmux capture-pane failed', true)
      return textResult(truncateOutput(res.stdout.trimEnd()))
    },
  )

  if (profile !== 'readonly') {
    server.registerTool(
      track('write_file'),
      {
        description:
          profile === 'workspace'
            ? `Write or append UTF-8 text inside allowed workspace roots (${workspaceRoots.join(', ')}).`
            : 'Write or append UTF-8 text to a file on this Linux host.',
        inputSchema: {
          filePath: z.string().min(1).describe('Target file path'),
          content: z.string().describe('File contents to write or append'),
          append: z.boolean().optional().describe('Append instead of overwriting (default false)'),
          createDirs: z.boolean().optional().describe('Create parent directories if missing (default true)'),
        },
        annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: false },
      },
      async ({ filePath, content, append = false, createDirs = true }) => {
        const t0 = Date.now()
        try {
          const resolved = await resolveControlledPath(filePath, profile, workspaceRoots, defaultCwd)
          if (createDirs) await fs.mkdir(path.dirname(resolved), { recursive: true })
          if (append) await fs.appendFile(resolved, content, 'utf8')
          else await fs.writeFile(resolved, content, 'utf8')
          const bytes = Buffer.byteLength(content, 'utf8')
          await recordAudit('write_file', t0, `${resolved} (${bytes} bytes, append=${append})`, true, {
            exitCode: 0,
          })
          return textResult(JSON.stringify({ ok: true, path: resolved, bytes, append }))
        } catch (err) {
          const msg = err instanceof Error ? err.message : String(err)
          await recordAudit('write_file', t0, filePath, false, { error: msg })
          return textResult(msg, true)
        }
      },
    )

    server.registerTool(
      track('exec'),
      {
        description:
          profile === 'workspace'
            ? `Execute a bash command with cwd confined under workspace roots (${workspaceRoots.join(', ')}).`
            : 'Execute a bash command on this host.',
        inputSchema: {
          command: z.string().min(1).describe('Shell command passed to `bash -lc`'),
          cwd: z.string().optional().describe(`Working directory (defaults to ${defaultCwd})`),
          timeoutMs: z.number().int().min(1000).max(120000).optional().describe('Timeout ms (default 30000, max 120000)'),
        },
        annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: false },
      },
      async ({ command, cwd, timeoutMs }) => {
        const t0 = Date.now()
        try {
          const workdir = await resolveControlledPath(cwd || defaultCwd, profile, workspaceRoots, defaultCwd)
          const result = await runShell(command, workdir, timeoutMs ?? 30_000)
          const ok = result.exitCode === 0 && !result.timedOut
          await recordAudit('exec', t0, `${workdir} $ ${command.slice(0, 240)}`, ok, {
            exitCode: result.exitCode,
          })
          return textResult(JSON.stringify(result, null, 2), !ok)
        } catch (err) {
          const msg = err instanceof Error ? err.message : String(err)
          await recordAudit('exec', t0, `${cwd || defaultCwd} $ ${command.slice(0, 240)}`, false, {
            error: msg,
          })
          return textResult(msg, true)
        }
      },
    )
  }

  return { server, profile, workspaceRoots, registeredTools }
}
