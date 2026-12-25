import { defineConfig } from 'vitepress'

const base = '/tsunagi/'
const url = `https://justkatze.github.io${base}`
const description =
  'An ergonomic web framework for Rust. One type gives you parsing, validation, OpenAPI docs and a typed client.'

export default defineConfig({
  title: 'tsunagi',
  description,
  base,
  cleanUrls: true,
  lastUpdated: true,
  ignoreDeadLinks: 'localhostLinks',
  srcExclude: ['README.md'],
  sitemap: { hostname: url },
  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: `${base}logo.svg` }],
    ['meta', { name: 'theme-color', content: '#7c5cff' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:image', content: `${url}og.png` }],
    ['meta', { name: 'twitter:card', content: 'summary_large_image' }],
  ],
  transformHead: ({ pageData }) => [
    ['meta', { property: 'og:title', content: pageData.title || 'tsunagi' }],
    ['meta', { property: 'og:description', content: pageData.description || description }],
  ],
  markdown: {
    theme: { light: 'github-light', dark: 'github-dark' },
    config(md) {
      // The examples are also doctests: drop what rustdoc hides, and its flags.
      const fence = md.renderer.rules.fence!
      md.renderer.rules.fence = (tokens, index, ...rest) => {
        const token = tokens[index]
        if (/^rust\b/.test(token.info)) {
          token.info = token.info.replace(/^rust[,\w]*/, 'rust')
          token.content = token.content
            .split('\n')
            .filter((line) => !/^\s*#( |$)/.test(line))
            .join('\n')
        }
        return fence(tokens, index, ...rest)
      }
    },
  },
  themeConfig: {
    logo: '/logo.svg',
    search: { provider: 'local' },
    nav: [
      { text: 'Guide', link: '/guide/getting-started', activeMatch: '/guide/' },
      { text: 'API reference', link: 'https://docs.rs/tsunagi-web' },
    ],
    socialLinks: [{ icon: 'github', link: 'https://github.com/JustKatze/tsunagi' }],
    editLink: { pattern: 'https://github.com/JustKatze/tsunagi/edit/main/website/:path' },
    outline: [2, 3],
    sidebar: [
      {
        text: 'Start',
        items: [
          { text: 'Getting started', link: '/guide/getting-started' },
          { text: 'Coming from Elysia', link: '/guide/from-elysia' },
        ],
      },
      {
        text: 'Basics',
        items: [
          { text: 'Routing', link: '/guide/routing' },
          { text: 'Models', link: '/guide/models' },
          { text: 'Input', link: '/guide/input' },
          { text: 'Responses', link: '/guide/responses' },
          { text: 'Errors', link: '/guide/errors' },
        ],
      },
      {
        text: 'Building apps',
        items: [
          { text: 'Lifecycle', link: '/guide/lifecycle' },
          { text: 'Plugins and state', link: '/guide/plugins' },
          { text: 'Cookies', link: '/guide/cookies' },
          { text: 'Uploads', link: '/guide/uploads' },
        ],
      },
      {
        text: 'Realtime',
        items: [
          { text: 'WebSockets', link: '/guide/websockets' },
          { text: 'Server-sent events', link: '/guide/events' },
        ],
      },
      {
        text: 'Beyond the server',
        items: [
          { text: 'OpenAPI', link: '/guide/openapi' },
          { text: 'TypeScript client', link: '/guide/client' },
          { text: 'Testing', link: '/guide/testing' },
          { text: 'Deployment', link: '/guide/deployment' },
        ],
      },
    ],
  },
})
