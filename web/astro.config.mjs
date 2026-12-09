// @ts-check
import { defineConfig, envField } from 'astro/config';
import node from '@astrojs/node';
import react from '@astrojs/react';

// In development, forward API and media requests to the Rust server and
// uploads to tusd, so the
// browser sees one origin, as it will behind the reverse proxy in production.
const apiUrl = process.env.LEAFSHUTTER_API_URL ?? 'http://127.0.0.1:8080';
const tusdUrl = process.env.LEAFSHUTTER_TUSD_URL ?? 'http://127.0.0.1:1080';

export default defineConfig({
  // Every page is rendered per request, because access is checked per request.
  output: 'server',
  adapter: node({ mode: 'standalone' }),
  integrations: [react()],
  env: {
    schema: {
      // Read at runtime on the server, never sent to the browser.
      LEAFSHUTTER_API_URL: envField.string({
        context: 'server',
        access: 'secret',
        url: true,
        default: 'http://127.0.0.1:8080',
      }),
      // The site's public address, for canonical URLs and link previews.
      // Taken from the environment, never from the request's Host header.
      // `secret` although it isn't one: Astro inlines public server variables
      // at build time, and the image is built without it. Secret ones are
      // read when the server runs.
      LEAFSHUTTER_PUBLIC_URL: envField.string({
        context: 'server',
        access: 'secret',
        url: true,
        optional: true,
      }),
    },
  },
  vite: {
    server: {
      proxy: {
        '/api': apiUrl,
        '/media': apiUrl,
        // Keep the browser's Host: tusd builds the upload URLs it returns from
        // it, and they must stay on this origin.
        '/upload': { target: tusdUrl, changeOrigin: false, xfwd: true },
      },
    },
  },
});
