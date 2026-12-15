import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { promises as fs } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { appendAuditEvent } from '../src/audit.js'
import { parseProfile, parseWorkspaceRoots, resolveControlledPath } from '../src/policy.js'
import { createHostMcpServer } from '../src/server.js'

describe('host-mcp policy & profiles', () => {
  let tmpRoot: string

  beforeEach(async () => {
    tmpRoot = await fs.mkdtemp(path.join(os.tmpdir(), 'host-mcp-test-'))
    await fs.mkdir(path.join(tmpRoot, 'allowed', 'sub'), { recursive: true })
    await fs.mkdir(path.join(tmpRoot, 'outside'), { recursive: true })
    await fs.writeFile(path.join(tmpRoot, 'outside', 'secret.txt'), 'secret')
  })

  afterEach(async () => {
    await fs.rm(tmpRoot, { recursive: true, force: true })
  })

  test('parseProfile accepts valid values and rejects invalid ones', () => {
    expect(parseProfile(undefined)).toBe('admin')
    expect(parseProfile('readonly')).toBe('readonly')
    expect(parseProfile('WORKSPACE')).toBe('workspace')
    expect(() => parseProfile('superuser')).toThrow('Invalid HOST_MCP_PROFILE')
  })

  test('workspace mode allows paths inside root and rejects traversal or symlink escape', async () => {
    const allowedRoot = path.join(tmpRoot, 'allowed')
    const roots = parseWorkspaceRoots(allowedRoot)

    const okFile = await resolveControlledPath('sub/new.txt', 'workspace', roots, allowedRoot)
    expect(okFile).toBe(path.join(await fs.realpath(allowedRoot), 'sub', 'new.txt'))

    await expect(
      resolveControlledPath('../outside/secret.txt', 'workspace', roots, allowedRoot),
    ).rejects.toThrow('outside allowed workspace roots')

    const escapeLink = path.join(allowedRoot, 'escape-link')
    await fs.symlink(path.join(tmpRoot, 'outside'), escapeLink)
    await expect(
      resolveControlledPath('escape-link/secret.txt', 'workspace', roots, allowedRoot),
    ).rejects.toThrow('outside allowed workspace roots')
  })

  test('readonly profile omits exec and write_file tools', () => {
    const ro = createHostMcpServer({ profile: 'readonly', defaultCwd: tmpRoot })
    expect(ro.registeredTools).toEqual([
      'system_info',
      'harness_status',
      'read_file',
      'list_dir',
      'tmux_list',
      'tmux_capture',
    ])

    const ws = createHostMcpServer({
      profile: 'workspace',
      workspaceRoots: [tmpRoot],
      defaultCwd: tmpRoot,
    })
    expect(ws.registeredTools).toContain('write_file')
    expect(ws.registeredTools).toContain('exec')
  })

  test('appendAuditEvent appends valid JSONL line', async () => {
    const auditFile = path.join(tmpRoot, 'logs', 'audit.jsonl')
    await appendAuditEvent(auditFile, {
      ts: '2026-12-15T00:00:00.000Z',
      tool: 'exec',
      profile: 'workspace',
      target: '/tmp $ echo hi',
      exitCode: 0,
      durationMs: 12,
      ok: true,
    })
    const content = await fs.readFile(auditFile, 'utf8')
    const parsed = JSON.parse(content.trim())
    expect(parsed.tool).toBe('exec')
    expect(parsed.ok).toBe(true)
  })
})
