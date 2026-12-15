import { defineConfig } from 'astro/config'
import starlight from '@astrojs/starlight'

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
      favicon: '/brand/span-logo.png',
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
              attrs: { target: '_blank', rel: 'noopener' },
            },
            {
              label: 'GitHub Releases',
              link: 'https://github.com/sandikodev/span/releases',
              attrs: { target: '_blank', rel: 'noopener' },
            },
            {
              label: 'Supergateway Upstream',
              link: 'https://github.com/supercorp-ai/supergateway',
              attrs: { target: '_blank', rel: 'noopener' },
            },
          ],
        },
      ],
    }),
  ],
})
