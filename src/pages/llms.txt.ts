import type { APIRoute } from 'astro'
import { getCollection } from 'astro:content'
import { getLatestRelease, runtimes } from '../lib/releases'

export const GET: APIRoute = async () => {
  const latest = getLatestRelease()
  const docs = await getCollection('docs')
  const guides = docs
    .filter((entry) => entry.id.startsWith('guides/'))
    .sort((a, b) => (a.data.sidebar?.order ?? 99) - (b.data.sidebar?.order ?? 99))

  const lines = [
    '# Span',
    '',
    `> Local-first native bridge exposing your laptops, workstations, and Linux servers as named Span Agents to Cloud AI platforms (Gemini, ChatGPT, Claude, Kimi, DeepSeek) via native supergateway (${runtimes.supergateway_version}) and cloudflared (${runtimes.cloudflared_version}). Zero protocol wrappers.`,
    '',
    `Latest release: ${latest?.tag_name ?? 'v0.1.0-alpha.1'} (bundled Node ${runtimes.node_version}, MIT License).`,
    '',
    '## Documentation Guides',
    ...guides.map(
      (g) =>
        `- [${g.data.title}](https://sandikodev.github.io/span/${g.id}/): ${g.data.description ?? ''}`,
    ),
    '',
    '## Releases & Machine-Readable Reference',
    '- [Downloads & Releases](https://sandikodev.github.io/span/releases/): Windows MSI/ZIP, Linux tarball, Debian package, SHA256SUMS.',
    '- [Changelog](https://sandikodev.github.io/span/changelog/): Release history and architectural notes.',
    '- [Full Documentation (Single File)](https://sandikodev.github.io/span/llms-full.txt): Combined markdown guides, CLI reference, and multi-device servers.json examples.',
    '- [Source Repository](https://github.com/sandikodev/span): Rust CLI, native GUI, and standalone branch.',
    '',
  ]

  return new Response(lines.join('\n'), {
    headers: { 'Content-Type': 'text/markdown; charset=utf-8' },
  })
}
