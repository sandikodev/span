#!/usr/bin/env node
import { promises as fs } from 'node:fs'
import path from 'node:path'

const distDir = path.resolve(process.argv[2] || 'dist')
const errors = []
const warnings = []

function fail(msg) {
  errors.push(msg)
}

function warn(msg) {
  warnings.push(msg)
}

async function exists(relPath) {
  try {
    await fs.access(path.join(distDir, relPath))
    return true
  } catch {
    return false
  }
}

async function listHtmlFiles(dir, prefix = '') {
  const entries = await fs.readdir(dir, { withFileTypes: true })
  const out = []
  for (const e of entries) {
    const rel = path.posix.join(prefix, e.name)
    const full = path.join(dir, e.name)
    if (e.isDirectory()) out.push(...(await listHtmlFiles(full, rel)))
    else if (e.isFile() && e.name.endsWith('.html')) out.push(rel)
  }
  return out.sort()
}

function countDomStats(html) {
  const bodyIdx = html.indexOf('<body')
  const body = bodyIdx >= 0 ? html.slice(bodyIdx) : html
  const tags = body.match(/<\/?[a-zA-Z][a-zA-Z0-9:-]*\b[^>]*>/g) || []
  const voidTags = new Set([
    'area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input', 'link', 'meta', 'param', 'source', 'track', 'wbr',
  ])
  let depth = 0
  let maxDepth = 0
  let openings = 0
  for (const t of tags) {
    if (t.startsWith('</')) depth = Math.max(0, depth - 1)
    else {
      const name = t.slice(1).split(/[\s/>]/)[0].toLowerCase()
      openings++
      if (!t.endsWith('/>') && !voidTags.has(name)) {
        depth++
        if (depth > maxDepth) maxDepth = depth
      }
    }
  }
  return { openings, maxDepth }
}

async function resolveSpanHref(rawHref) {
  const [noHash] = rawHref.split('#')
  const [clean] = noHash.split('?')
  if (!clean.startsWith('/span')) return true
  const sub = clean.replace(/^\/span\/?/, '')
  if (!sub) return exists('index.html')
  if (await exists(sub)) return true
  if (await exists(path.posix.join(sub, 'index.html'))) return true
  return false
}

async function main() {
  const requiredFiles = [
    'robots.txt',
    'sitemap-index.xml',
    'sitemap-0.xml',
    'sitemap.xml',
    'llms.txt',
    'llms-full.txt',
    'manifest.webmanifest',
    'brand/favicon-48.png',
    'brand/apple-touch-icon.png',
  ]
  for (const f of requiredFiles) {
    if (!(await exists(f))) fail(`Missing required dist asset: ${f}`)
  }

  // Validate Sitemaps
  for (const sm of ['sitemap-0.xml', 'sitemap.xml']) {
    if (await exists(sm)) {
      const xml = await fs.readFile(path.join(distDir, sm), 'utf8')
      const locs = [...xml.matchAll(/<loc>(.*?)<\/loc>/g)].map((m) => m[1])
      if (locs.length < 7) fail(`${sm}: expected >= 7 <loc> entries, got ${locs.length}`)
      if (locs.some((u) => u.endsWith('/404/'))) fail(`${sm}: contains /404/ URL`)
      if (!xml.includes('<lastmod>')) fail(`${sm}: missing <lastmod> timestamps`)
    }
  }

  // Validate llms.txt (Lighthouse 13.5 spec)
  if (await exists('llms.txt')) {
    const llms = await fs.readFile(path.join(distDir, 'llms.txt'), 'utf8')
    if (llms.length < 50) fail('llms.txt must be >= 50 chars')
    if (!/^#\s+\S/m.test(llms)) fail('llms.txt missing top-level Markdown # H1')
    if (!/\[[^\]]+\]\(https?:\/\/[^)]+\)/.test(llms)) fail('llms.txt missing Markdown links')
  }

  // Validate Pagefind external CSS split
  const assetsDir = path.join(distDir, 'assets')
  const astroFiles = await fs.readdir(assetsDir)
  if (!astroFiles.some((f) => /^ui\..*\.css$/.test(f))) {
    fail('Expected lazy Pagefind CSS chunk dist/assets/ui.*.css to be extracted')
  }

  const htmlFiles = await listHtmlFiles(distDir)
  for (const rel of htmlFiles) {
    const html = await fs.readFile(path.join(distDir, rel), 'utf8')
    const is404 = rel === '404.html'

    // 1. Headings & Meta
    const h1Matches = html.match(/<h1\b[^>]*>/g) || []
    if (h1Matches.length !== 1) fail(`${rel}: expected exactly 1 <h1>, found ${h1Matches.length}`)

    const canon = html.match(/<link rel="canonical" href="([^"]+)"/)?.[1]
    if (!canon || !canon.endsWith('/')) fail(`${rel}: canonical missing trailing slash (${canon})`)

    if (is404 && !html.includes('content="noindex"')) {
      fail('404.html: missing <meta name="robots" content="noindex">')
    }

    // 2. Render-blocking stylesheets & inline font leaks
    const stylesheets = [...html.matchAll(/<link\b[^>]*rel=["']stylesheet["'][^>]*>/g)].map((m) => m[0])
    const blocking = stylesheets.filter((tag) => !tag.includes('media="print"'))
    if (blocking.length > 0) {
      fail(`${rel}: found ${blocking.length} render-blocking stylesheet(s): ${blocking.join(', ')}`)
    }

    const styles = [...html.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)].map((m) => m[1])
    const mainCss = styles[0] || ''
    if (mainCss.includes('data:font/')) fail(`${rel}: base64 data:font/ leaked into inlined CSS`)
    const fontFaceCount = (mainCss.match(/@font-face/g) || []).length
    if (fontFaceCount > 6) fail(`${rel}: expected <= 6 Latin @font-face rules, got ${fontFaceCount}`)

    // 3. Images width/height & DOM bounds
    const imgs = [...html.matchAll(/<img\b[^>]*>/g)].map((m) => m[0])
    for (const img of imgs) {
      if (!img.includes('width=') || !img.includes('height=')) {
        fail(`${rel}: <img> missing explicit width/height -> ${img}`)
      }
    }

    const dom = countDomStats(html)
    if (dom.openings > 1200) warn(`${rel}: high DOM node count (${dom.openings})`)

    // 4. JSON-LD syntax check
    const ldScripts = [...html.matchAll(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/g)]
    if (!is404 && ldScripts.length === 0) fail(`${rel}: missing JSON-LD structured data`)
    for (const m of ldScripts) {
      try {
        JSON.parse(m[1])
      } catch (e) {
        fail(`${rel}: invalid JSON-LD (${e.message})`)
      }
    }

    // 5. Internal link resolution
    const hrefs = [...html.matchAll(/\b(?:href|src)="(\/span[^"]*)"/g)].map((m) => m[1])
    for (const href of hrefs) {
      if (!(await resolveSpanHref(href))) {
        fail(`${rel}: broken internal /span asset or link -> ${href}`)
      }
    }
  }

  if (warnings.length > 0) {
    console.warn('[audit-site] Warnings:')
    for (const w of warnings) console.warn(`  - ${w}`)
  }

  if (errors.length > 0) {
    console.error(`[audit-site] FAILED (${errors.length} error(s)):`)
    for (const e of errors) console.error(`  - ${e}`)
    process.exit(1)
  }

  console.log(
    `[audit-site] PASS across ${htmlFiles.length} HTML routes, sitemaps, llms.txt, CSS reversing, images, and internal links.`,
  )
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
