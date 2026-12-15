#!/usr/bin/env node
import { execFileSync } from 'node:child_process'
import { promises as fs } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import sharp from 'sharp'

if (process.env.SKIP_SYNC === '1') {
  console.log('[sync-docs] SKIP_SYNC=1 set; skipping.')
  process.exit(0)
}

function parseArgs(argv) {
  const args = {}
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--source' && argv[i + 1]) args.source = argv[++i]
    else if (argv[i] === '--target' && argv[i + 1]) args.target = argv[++i]
  }
  return args
}

const GUIDE_META = {
  'getting-started.md': {
    order: 1,
    description: 'Install Span on Windows, Linux, or macOS and expose your first MCP endpoint.',
  },
  'multi-device.md': {
    order: 2,
    description: 'Turn laptops, school PCs, and headless servers into named Span Agents for one cloud AI.',
  },
  'connecting-clients.md': {
    order: 3,
    description: 'Connect Gemini, ChatGPT, Claude, Cursor, Claude Desktop, and CLI agents.',
  },
  'mcp-servers.md': {
    order: 4,
    description: 'Curated community MCP servers and multi-server servers.json recipes.',
  },
  'cli-and-config.md': {
    order: 5,
    description: 'Complete CLI command reference, config.toml settings, and bundled runtimes.',
  },
  'site-maintenance.md': {
    order: 6,
    description: 'Static/dynamic auditing, build reversing, GSC sitemaps, and agentic SEO toolkit for contributors.',
  },
}

const GUIDE_SLUGS = {
  'getting-started.md': '/span/guides/getting-started/',
  'multi-device.md': '/span/guides/multi-device/',
  'connecting-clients.md': '/span/guides/connecting-clients/',
  'mcp-servers.md': '/span/guides/mcp-servers/',
  'cli-and-config.md': '/span/guides/cli-and-config/',
  'site-maintenance.md': '/span/guides/site-maintenance/',
}

function extractTitleAndBody(raw, fallbackTitle) {
  const lines = raw.replace(/\r\n/g, '\n').split('\n')
  let title = fallbackTitle
  let startIdx = 0
  for (let i = 0; i < lines.length; i++) {
    const trimmed = lines[i].trim()
    if (!trimmed) continue
    if (trimmed.startsWith('# ')) {
      title = trimmed.slice(2).trim()
      startIdx = i + 1
    }
    break
  }
  let body = lines.slice(startIdx).join('\n').replace(/^\n+/, '')
  for (const [file, href] of Object.entries(GUIDE_SLUGS)) {
    body = body.replaceAll(`./${file}`, href)
  }
  return { title, body }
}

async function main() {
  const { source: explicitSource, target: explicitTarget } = parseArgs(process.argv.slice(2))
  const targetDir = path.resolve(explicitTarget ?? process.cwd())

  let sourceDir = explicitSource ? path.resolve(explicitSource) : undefined
  let tempDir

  if (!sourceDir) {
    tempDir = await fs.mkdtemp(path.join(os.tmpdir(), 'span-main-sync-'))
    const gitRef = process.env.SPAN_MAIN_REF || 'main'
    try {
      const tarBuf = execFileSync('git', ['archive', '--format=tar', gitRef], {
        cwd: targetDir,
        maxBuffer: 64 * 1024 * 1024,
      })
      execFileSync('tar', ['-xf', '-', '-C', tempDir], { input: tarBuf })
      sourceDir = tempDir
    } catch (err) {
      throw new Error(
        `Failed to resolve main docs from git (${gitRef}) and no --source provided: ${err.message}`,
      )
    }
  }

  try {
    const guidesSrc = path.join(sourceDir, 'docs', 'guides')
    const guidesDest = path.join(targetDir, 'src', 'content', 'docs', 'guides')
    await fs.rm(guidesDest, { recursive: true, force: true })
    await fs.mkdir(guidesDest, { recursive: true })

    const guideFiles = (await fs.readdir(guidesSrc)).filter((f) => f.endsWith('.md'))
    for (const file of guideFiles) {
      const raw = await fs.readFile(path.join(guidesSrc, file), 'utf8')
      const meta = GUIDE_META[file] ?? { order: 99, description: '' }
      const { title, body } = extractTitleAndBody(raw, file.replace(/\.md$/, ''))
      const frontmatter = [
        '---',
        `title: ${JSON.stringify(title)}`,
        `description: ${JSON.stringify(meta.description)}`,
        `editUrl: ${JSON.stringify(`https://github.com/sandikodev/span/edit/main/docs/guides/${file}`)}`,
        'sidebar:',
        `  order: ${meta.order}`,
        '---',
        '',
      ].join('\n')
      await fs.writeFile(path.join(guidesDest, file), frontmatter + body, 'utf8')
    }

    const changelogRaw = await fs.readFile(path.join(sourceDir, 'CHANGELOG.md'), 'utf8')
    const changelogParsed = extractTitleAndBody(changelogRaw, 'Changelog')
    const changelogFrontmatter = [
      '---',
      'title: "Changelog"',
      'description: "Release history and notable changes in Span."',
      'editUrl: "https://github.com/sandikodev/span/edit/main/CHANGELOG.md"',
      'tableOfContents:',
      '  minHeadingLevel: 2',
      '  maxHeadingLevel: 3',
      '---',
      '',
    ].join('\n')
    await fs.writeFile(
      path.join(targetDir, 'src', 'content', 'docs', 'changelog.md'),
      changelogFrontmatter + changelogParsed.body,
      'utf8',
    )

    const dataDest = path.join(targetDir, 'src', 'data')
    await fs.mkdir(dataDest, { recursive: true })
    await fs.copyFile(path.join(sourceDir, 'runtimes.json'), path.join(dataDest, 'runtimes.json'))

    const publicBrand = path.join(targetDir, 'public', 'brand')
    const srcBrand = path.join(targetDir, 'src', 'assets', 'brand')
    const publicScreens = path.join(targetDir, 'public', 'screenshots')
    const srcScreens = path.join(targetDir, 'src', 'assets', 'screenshots')
    await fs.mkdir(publicBrand, { recursive: true })
    await fs.mkdir(srcBrand, { recursive: true })
    await fs.mkdir(publicScreens, { recursive: true })
    await fs.mkdir(srcScreens, { recursive: true })

    for (const file of await fs.readdir(path.join(sourceDir, 'assets', 'brand'))) {
      const srcFile = path.join(sourceDir, 'assets', 'brand', file)
      await fs.copyFile(srcFile, path.join(srcBrand, file))
      if (file === 'social-preview.png') {
        await sharp(srcFile)
          .png({ compressionLevel: 9, palette: true, quality: 85 })
          .toFile(path.join(publicBrand, file))
      } else {
        await fs.copyFile(srcFile, path.join(publicBrand, file))
      }
    }

    const logoSrc = path.join(sourceDir, 'assets', 'brand', 'span-logo.png')
    await Promise.all([
      sharp(logoSrc)
        .resize(48, 48)
        .png({ compressionLevel: 9 })
        .toFile(path.join(publicBrand, 'favicon-48.png')),
      sharp(logoSrc)
        .resize(180, 180)
        .png({ compressionLevel: 9 })
        .toFile(path.join(publicBrand, 'apple-touch-icon.png')),
      sharp(logoSrc)
        .resize(192, 192)
        .png({ compressionLevel: 9 })
        .toFile(path.join(publicBrand, 'icon-192.png')),
      sharp(logoSrc)
        .resize(512, 512)
        .png({ compressionLevel: 9, palette: true })
        .toFile(path.join(publicBrand, 'icon-512.png')),
    ])

    for (const file of await fs.readdir(path.join(sourceDir, 'assets', 'screenshots'))) {
      const srcFile = path.join(sourceDir, 'assets', 'screenshots', file)
      await fs.copyFile(srcFile, path.join(publicScreens, file))
      await fs.copyFile(srcFile, path.join(srcScreens, file))
    }

    const releasesDest = path.join(dataDest, 'releases.json')
    const hasReleases = await fs
      .access(releasesDest)
      .then(() => true)
      .catch(() => false)

    if (!hasReleases) {
      let written = false
      try {
        const res = await fetch(
          'https://api.github.com/repos/sandikodev/span/releases?per_page=10',
          { headers: { Accept: 'application/vnd.github+json', 'User-Agent': 'span-docs-sync' } },
        )
        if (res.ok) {
          const json = await res.json()
          if (Array.isArray(json) && json.length > 0) {
            await fs.writeFile(releasesDest, JSON.stringify(json, null, 2), 'utf8')
            written = true
          }
        }
      } catch {
        // Offline build falls back cleanly to releases.fallback.json
      }
      if (!written) {
        await fs.copyFile(path.join(dataDest, 'releases.fallback.json'), releasesDest)
      }
    }

    console.log(
      `[sync-docs] Synced ${guideFiles.length} guides, CHANGELOG, runtimes.json, and brand assets from ${sourceDir}`,
    )
  } finally {
    if (tempDir) await fs.rm(tempDir, { recursive: true, force: true })
  }
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
