// https://nuxt.com/docs/api/configuration/nuxt-config
const api = process.env.BAILEE_API ?? 'http://127.0.0.1:8025'

export default defineNuxtConfig({
  compatibilityDate: '2025-07-15',
  devtools: { enabled: false },
  // Pure SPA: the Rust server embeds the generated files and serves them.
  ssr: false,
  css: ['~/assets/main.css'],
  app: {
    head: {
      title: 'bailee',
      htmlAttrs: { lang: 'en' },
      meta: [
        { name: 'viewport', content: 'width=device-width, initial-scale=1' },
        { name: 'color-scheme', content: 'light dark' },
      ],
      link: [{ rel: 'icon', type: 'image/svg+xml', href: '/favicon.svg' }],
    },
  },
  nitro: {
    // `pnpm dev` talks to a running bailee server.
    devProxy: {
      '/api': { target: `${api}/api`, changeOrigin: true, ws: true },
    },
  },
})
