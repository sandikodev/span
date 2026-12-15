import { defineConfig } from 'astro/config'
import starlight from '@astrojs/starlight'

export default defineConfig({
  site: 'https://sandikodev.github.io',
  base: '/span',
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
