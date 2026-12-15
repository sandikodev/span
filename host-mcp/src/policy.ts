import { promises as fs } from 'node:fs'
import path from 'node:path'

export type HostProfile = 'readonly' | 'workspace' | 'admin'

export const DEFAULT_WORKSPACE_ROOT = process.cwd()

export function parseProfile(raw?: string): HostProfile {
  const val = (raw ?? 'admin').trim().toLowerCase()
  if (val === 'readonly' || val === 'workspace' || val === 'admin') {
    return val
  }
  throw new Error(
    `Invalid HOST_MCP_PROFILE "${raw}": expected "readonly", "workspace", or "admin"`,
  )
}

export function parseWorkspaceRoots(
  raw?: string,
  fallback = DEFAULT_WORKSPACE_ROOT,
): string[] {
  const items = (raw ?? fallback)
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean)
    .map((p) => path.resolve(p))
  return items.length > 0 ? items : [path.resolve(fallback)]
}

function isInsideRoot(candidate: string, root: string): boolean {
  const rel = path.relative(root, candidate)
  return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel))
}

async function realpathNearest(targetPath: string): Promise<string> {
  const abs = path.resolve(targetPath)
  const missingTail: string[] = []
  let probe = abs
  while (true) {
    try {
      const real = await fs.realpath(probe)
      return missingTail.length > 0
        ? path.join(real, ...missingTail.reverse())
        : real
    } catch (err) {
      const parent = path.dirname(probe)
      if (parent === probe) throw err
      missingTail.push(path.basename(probe))
      probe = parent
    }
  }
}

/**
 * Resolve `inputPath` relative to `defaultCwd`, resolving symlinks on the
 * deepest existing ancestor so workspace confinement cannot be bypassed via `..`
 * or symlink escapes.
 */
export async function resolveControlledPath(
  inputPath: string,
  profile: HostProfile,
  workspaceRoots: string[],
  defaultCwd: string,
): Promise<string> {
  const candidate = path.isAbsolute(inputPath)
    ? path.resolve(inputPath)
    : path.resolve(defaultCwd, inputPath)
  if (profile !== 'workspace') return candidate

  const realCandidate = await realpathNearest(candidate)
  const realRoots = await Promise.all(
    workspaceRoots.map((r) => realpathNearest(r).catch(() => path.resolve(r))),
  )
  if (!realRoots.some((root) => isInsideRoot(realCandidate, root))) {
    throw new Error(
      `Path "${candidate}" is outside allowed workspace roots (${realRoots.join(', ')})`,
    )
  }
  return realCandidate
}
