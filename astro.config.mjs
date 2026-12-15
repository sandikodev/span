import { promises as fs } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { defineConfig } from 'astro/config'
import starlight from '@astrojs/starlight'

/** Enhance Astro's generated sitemaps with <lastmod>, <changefreq>, <priority> and a flat /sitemap.xml alias. */
function enhanceSitemaps() {
  return {
    name: 'span-enhance-sitemaps',
    hooks: {
      'astro:build:done': async ({ dir }) => {
        const outDir = fileURLToPath(dir)
        const now = new Date().toISOString()
        const sitemap0Path = path.join(outDir, 'sitemap-0.xml')
        const sitemapIndexPath = path.join(outDir, 'sitemap-index.xml')
        const flatSitemapPath = path.join(outDir, 'sitemap.xml')

        try {
          const raw0 = await fs.readFile(sitemap0Path, 'utf8')
          const locs = [...raw0.matchAll(/<loc>(.*?)<\/loc>/g)]
            .map((m) => m[1])
            .filter((u) => !u.endsWith('/404/'))

          const urlEntries = locs
            .map((loc) => {
              let changefreq = 'weekly'
              let priority = '0.7'
              if (loc === 'https://sandikodev.github.io/span/') {
                changefreq = 'daily'
                priority = '1.0'
              } else if (loc.endsWith('/releases/')) {
                changefreq = 'weekly'
                priority = '0.9'
              } else if (loc.includes('/guides/')) {
                changefreq = 'weekly'
                priority = '0.8'
              }
              return `<url><loc>${loc}</loc><lastmod>${now}</lastmod><changefreq>${changefreq}</changefreq><priority>${priority}</priority></url>`
            })
            .join('')

          const flatXml =
            `<?xml version="1.0" encoding="UTF-8"?>` +
            `<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">${urlEntries}</urlset>`

          await fs.writeFile(sitemap0Path, flatXml, 'utf8')
          await fs.writeFile(flatSitemapPath, flatXml, 'utf8')

          const idxXml =
            `<?xml version="1.0" encoding="UTF-8"?>` +
            `<sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">` +
            `<sitemap><loc>https://sandikodev.github.io/span/sitemap-0.xml</loc><lastmod>${now}</lastmod></sitemap>` +
            `</sitemapindex>`
          await fs.writeFile(sitemapIndexPath, idxXml, 'utf8')
        } catch (err) {
          console.warn('[span-enhance-sitemaps] skipped:', err)
        }
      },
    },
  }
}

function wrapMarkdownTables() {
  return (tree) => {
    const visit = (node) => {
      if (!node || !Array.isArray(node.children)) return
      const isAlreadyWrapped =
        node.type === 'element' &&
        node.tagName === 'div' &&
        Array.isArray(node.properties?.className) &&
        node.properties.className.includes('span-table-wrap')

      for (let i = 0; i < node.children.length; i++) {
        const child = node.children[i]
        if (!isAlreadyWrapped && child && child.type === 'element' && child.tagName === 'table') {
          node.children[i] = {
            type: 'element',
            tagName: 'div',
            properties: { className: ['span-table-wrap', 'not-content'] },
            children: [child],
          }
        } else {
          visit(child)
        }
      }
    }
    visit(tree)
  }
}

export default defineConfig({
  site: 'https://sandikodev.github.io',
  base: '/span',
  trailingSlash: 'always',
  build: {
    inlineStylesheets: 'always',
    assets: 'assets',
  },
  markdown: {
    rehypePlugins: [wrapMarkdownTables],
  },
  integrations: [
    starlight({
      title: 'Span',
      description:
        'Connect all your devices as Span Agents to Gemini, ChatGPT, Claude, and other cloud AI platforms through native supergateway + tunnel.',
      logo: {
        src: './src/assets/brand/span-logo.png',
        alt: 'Span Logo',
      },
      favicon: '/brand/favicon-48.png',
      expressiveCode: {
        emitExternalStylesheet: false,
      },
      components: {
        Head: './src/components/Head.astro',
        Header: './src/components/Header.astro',
        Hero: './src/components/Hero.astro',
        Search: './src/components/Search.astro',
        SiteTitle: './src/components/SiteTitle.astro',
      },
      head: [
        {
          tag: 'meta',
          attrs: {
            property: 'og:image',
            content: 'https://sandikodev.github.io/span/brand/social-preview.png',
          },
        },
        {
          tag: 'meta',
          attrs: {
            name: 'twitter:image',
            content: 'https://sandikodev.github.io/span/brand/social-preview.png',
          },
        },
      ],
      social: {
        github: 'https://github.com/sandikodev/span',
      },
      customCss: ['./src/styles/custom.css'],
      editLink: {
        baseUrl: 'https://github.com/sandikodev/span/edit/main/docs/',
      },
      sidebar: [
        {
          label: 'Guides',
          autogenerate: { directory: 'guides' },
        },
        {
          label: 'Releases & Versions',
          items: [
            { label: 'Downloads & Releases', link: '/releases/' },
            { label: 'Changelog', link: '/changelog/' },
          ],
        },
        {
          label: 'Resources',
          items: [
            {
              label: 'Standalone Terminal Setup',
              link: 'https://github.com/sandikodev/span/tree/standalone',
              attrs: { target: '_blank', rel: 'noopener noreferrer' },
            },
            {
              label: 'GitHub Releases',
              link: 'https://github.com/sandikodev/span/releases',
              attrs: { target: '_blank', rel: 'noopener noreferrer' },
            },
            {
              label: 'Supergateway Upstream',
              link: 'https://github.com/supercorp-ai/supergateway',
              attrs: { target: '_blank', rel: 'noopener noreferrer' },
            },
          ],
        },
      ],
    }),
    enhanceSitemaps(),
  ],
})
