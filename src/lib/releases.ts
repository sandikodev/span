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
        label: 'Windows Installer (.msi)',
        subtitle: 'Desktop GUI + CLI + bundled Node, supergateway & cloudflared',
        recommended: true,
        asset,
      })
    } else if (asset.name.includes('windows') && asset.name.endsWith('.zip')) {
      mapped.push({
        platform: 'windows',
        label: 'Windows Portable (.zip)',
        subtitle: 'Extract & run anywhere with bundled ./runtimes/ (no admin)',
        asset,
      })
    } else if (asset.name.includes('linux') && asset.name.endsWith('.tar.gz')) {
      mapped.push({
        platform: 'linux',
        label: 'Linux Portable (.tar.gz)',
        subtitle: 'Works on any x86_64 distro or WSL2 with bundled ./runtimes/',
        recommended: true,
        asset,
      })
    } else if (asset.name.endsWith('.deb')) {
      mapped.push({
        platform: 'linux',
        label: 'Debian / Ubuntu (.deb)',
        subtitle: 'Binaries only (uses system Node/Bun, supergateway & cloudflared)',
        asset,
      })
    } else if (asset.name === 'SHA256SUMS') {
      mapped.push({
        platform: 'checksums',
        label: 'SHA256SUMS',
        subtitle: 'Verify integrity of every release archive',
        asset,
      })
    }
  }
  return mapped
}
