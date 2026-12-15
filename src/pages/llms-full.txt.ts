import type { APIRoute } from 'astro'
import { getCollection } from 'astro:content'
import { getLatestRelease, runtimes } from '../lib/releases'

export const GET: APIRoute = async () => {
  const latest = getLatestRelease()
  const docs = await getCollection('docs')
  const guides = docs
    .filter((entry) => entry.id.startsWith('guides/'))
    .sort((a, b) => (a.data.sidebar?.order ?? 99) - (b.data.sidebar?.order ?? 99))

  const sections = [
    '# Span — Full Documentation Reference',
    '',
    `> Version: ${latest?.tag_name ?? 'v0.1.0-alpha.1'} | Node ${runtimes.node_version} | supergateway ${runtimes.supergateway_version} | cloudflared ${runtimes.cloudflared_version}`,
    '',
    'Span connects local MCP stdio servers directly to HTTPS/Streamable-HTTP endpoints using native supergateway + cloudflared, with zero intermediate relay or custom auth proxy.',
    '',
  ]

  for (const guide of guides) {
    sections.push(`---\n\n## ${guide.data.title}\n`)
    if (guide.data.description) sections.push(`_${guide.data.description}_\n`)
    sections.push((guide.body ?? '').trim(), '')
  }

  return new Response(sections.join('\n'), {
    headers: { 'Content-Type': 'text/markdown; charset=utf-8' },
  })
}
