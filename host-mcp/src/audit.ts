import { promises as fs } from 'node:fs'
import path from 'node:path'

export interface AuditEvent {
  ts: string
  tool: string
  profile: string
  target?: string
  exitCode?: number | null
  durationMs: number
  ok: boolean
  error?: string
}

export async function appendAuditEvent(
  logPath: string | undefined,
  event: AuditEvent,
): Promise<void> {
  if (!logPath) return
  try {
    await fs.mkdir(path.dirname(logPath), { recursive: true })
    await fs.appendFile(logPath, `${JSON.stringify(event)}\n`, 'utf8')
  } catch {
    // Best-effort audit logging must not crash tool execution
  }
}
