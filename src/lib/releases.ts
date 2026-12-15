import releasesData from '../data/releases.json'
import runtimesData from '../data/runtimes.json'

export interface ReleaseAsset {
  name: string
  size: number
  browser_download_url: string
  digest?: string
}

export interface GithubRelease {
  tag_name: string
  name: string
  prerelease: boolean
  published_at: string
  html_url: string
  body?: string
  assets: ReleaseAsset[]
}

export const releases: GithubRelease[] = releasesData as GithubRelease[]
export const runtimes = runtimesData

export function getLatestRelease(): GithubRelease | undefined {
  return releases[0]
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '—'
  const mib = bytes / (1024 * 1024)
  if (mib >= 1) return `${mib.toFixed(1)} MiB`
  const kib = bytes / 1024
  return `${kib.toFixed(1)} KiB`
}

export interface ClassifiedAsset {
  platform: 'windows' | 'linux' | 'checksums'
  order: number
  label: string
  subtitle: string
  recommended?: boolean
  asset: ReleaseAsset
}

export function classifyReleaseAssets(release: GithubRelease): ClassifiedAsset[] {
  const mapped: ClassifiedAsset[] = []
  for (const asset of release.assets) {
    if (asset.name.endsWith('.msi')) {
      mapped.push({
        platform: 'windows',
        order: 1,
        label: 'Windows Installer (.msi)',
        subtitle: 'Desktop GUI + CLI + bundled Node, supergateway & cloudflared',
        recommended: true,
        asset,
      })
    } else if (asset.name.includes('windows') && asset.name.endsWith('.zip')) {
      mapped.push({
        platform: 'windows',
        order: 2,
        label: 'Windows Portable (.zip)',
        subtitle: 'Extract & run anywhere with bundled ./runtimes/ (no admin)',
        asset,
      })
    } else if (asset.name.includes('linux') && asset.name.endsWith('.tar.gz')) {
      mapped.push({
        platform: 'linux',
        order: 3,
        label: 'Linux Portable (.tar.gz)',
        subtitle: 'Works on any x86_64 distro or WSL2 with bundled ./runtimes/',
        recommended: true,
        asset,
      })
    } else if (asset.name.endsWith('.deb')) {
      mapped.push({
        platform: 'linux',
        order: 4,
        label: 'Debian / Ubuntu (.deb)',
        subtitle: 'Binaries only (uses system Node/Bun, supergateway & cloudflared)',
        asset,
      })
    } else if (asset.name === 'SHA256SUMS') {
      mapped.push({
        platform: 'checksums',
        order: 99,
        label: 'SHA256SUMS',
        subtitle: 'Verify integrity of every release archive',
        asset,
      })
    }
  }
  return mapped.sort((a, b) => a.order - b.order)
}

function escapeHtml(input: string): string {
  return input
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}

function isSafeHttpUrl(url: string): boolean {
  return /^https?:\/\/[^\s<>"']+$/i.test(url)
}

function formatBareUrlLabel(cleanUrl: string, fallback: string): string {
  const commitsMatch = cleanUrl.match(/^https:\/\/github\.com\/[^/]+\/[^/]+\/commits\/([^/?#]+)$/)
  if (commitsMatch) {
    return `Compare commits (${escapeHtml(commitsMatch[1])}) →`
  }
  const compareMatch = cleanUrl.match(/^https:\/\/github\.com\/[^/]+\/[^/]+\/compare\/([^/?#]+)$/)
  if (compareMatch) {
    return `Compare (${escapeHtml(compareMatch[1])}) →`
  }
  return fallback
}

function formatInlineMarkdown(escapedLine: string): string {
  const tokens: string[] = []
  const reserve = (html: string): string => {
    const idx = tokens.push(html) - 1
    return `\u0000TOK${idx}\u0000`
  }

  // 1. Protect inline code spans first
  let out = escapedLine.replace(/`([^`]+)`/g, (_m, code) => reserve(`<code>${code}</code>`))

  // 2. Markdown links [label](https://...)
  out = out.replace(/\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g, (_m, label, rawUrl) => {
    const cleanUrl = rawUrl.replace(/&amp;/g, '&')
    if (!isSafeHttpUrl(cleanUrl)) return label
    const safeHref = escapeHtml(cleanUrl)
    return reserve(`<a href="${safeHref}" target="_blank" rel="noopener noreferrer">${label}</a>`)
  })

  // 3. Bare https:// / http:// URLs (trimming trailing punctuation)
  out = out.replace(/(https?:\/\/[^\s<]+)/g, (match) => {
    let url = match
    let trailing = ''
    while (/[.,;:!?)]$/.test(url)) {
      if (url.endsWith(')') && (url.match(/\(/g)?.length ?? 0) >= (url.match(/\)/g)?.length ?? 0)) {
        break
      }
      trailing = url.slice(-1) + trailing
      url = url.slice(0, -1)
    }
    const cleanUrl = url.replace(/&amp;/g, '&')
    if (!isSafeHttpUrl(cleanUrl)) return match
    const safeHref = escapeHtml(cleanUrl)
    const label = formatBareUrlLabel(cleanUrl, url)
    return reserve(`<a href="${safeHref}" target="_blank" rel="noopener noreferrer">${label}</a>`) + trailing
  })

  // 4. Bold (**text**)
  out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')

  // Restore protected tokens
  return out.replace(/\u0000TOK(\d+)\u0000/g, (_m, idx) => tokens[Number(idx)] ?? '')
}

export function renderReleaseNotesHtml(raw: string): string {
  const normalized = raw.replace(/\r\n/g, '\n').trim()
  if (!normalized) return ''

  const lines = normalized.split('\n')
  const blocks: string[] = []
  let listItems: string[] = []
  let paraLines: string[] = []

  const flushList = () => {
    if (listItems.length > 0) {
      blocks.push(`<ul>${listItems.map((item) => `<li>${item}</li>`).join('')}</ul>`)
      listItems = []
    }
  }

  const flushPara = () => {
    if (paraLines.length > 0) {
      blocks.push(`<p>${paraLines.join('<br />')}</p>`)
      paraLines = []
    }
  }

  for (const line of lines) {
    const trimmed = line.trim()
    if (!trimmed) {
      flushList()
      flushPara()
      continue
    }

    const headingMatch = trimmed.match(/^(#{1,4})\s+(.+)$/)
    if (headingMatch) {
      flushList()
      flushPara()
      const level = headingMatch[1].length <= 2 ? 3 : 4
      const text = formatInlineMarkdown(escapeHtml(headingMatch[2]))
      blocks.push(`<h${level}>${text}</h${level}>`)
      continue
    }

    const bulletMatch = trimmed.match(/^[-*]\s+(.+)$/)
    if (bulletMatch) {
      flushPara()
      listItems.push(formatInlineMarkdown(escapeHtml(bulletMatch[1])))
      continue
    }

    flushList()
    paraLines.push(formatInlineMarkdown(escapeHtml(trimmed)))
  }

  flushList()
  flushPara()
  return blocks.join('')
}
