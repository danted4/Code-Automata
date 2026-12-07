import { readFileSync } from 'node:fs';
import { fileURLToPath, URL } from 'node:url';
import react from '@vitejs/plugin-react';
import type { Plugin } from 'vite';
import { defineConfig } from 'vitest/config';
import { colorScheme, themeVars } from './src/lib/themes/css-vars';
import { themes } from './src/lib/themes/theme-config';
import { SIDEBAR_CLOSED_WIDTH, SIDEBAR_OPEN_WIDTH } from './src/store/sidebar-store';

// `yarn dev` and `yarn preview` forward /api to a running `ca-server` and add its token, so the
// browser never holds it. Start the server with the same values:
//   cargo run -p code-automata-server --bin ca-server -- --port 7878 --token dev
const serverUrl = process.env.CA_SERVER_URL ?? 'http://127.0.0.1:7878';
const serverToken = process.env.CA_SERVER_TOKEN ?? 'dev';
const proxy = {
  '/api': {
    target: serverUrl,
    // The server accepts only its own Host (127.0.0.1:<port>).
    changeOrigin: true,
    headers: { Authorization: `Bearer ${serverToken}` },
  },
};

const pkg = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8'));

/**
 * What `public/boot.js` needs to draw the start-up skeleton in the user's theme before any bundle
 * loads: every theme's CSS variables and color scheme, and the sidebar's two widths. Put into
 * `index.html` as JSON (never executed, so the CSP's `script-src 'self'` holds), from the same
 * code the app uses, so the two cannot drift.
 */
function bootData(): Plugin {
  const data = {
    themes: Object.fromEntries(
      Object.entries(themes).map(([name, t]) => [
        name,
        { vars: themeVars(t.colors), scheme: colorScheme(t.colors) },
      ])
    ),
    sidebar: { open: SIDEBAR_OPEN_WIDTH, closed: SIDEBAR_CLOSED_WIDTH },
  };
  // No "<" in the JSON, so nothing in it can end the script element.
  const json = JSON.stringify(data).replace(/</g, '\\u003c');
  return {
    name: 'boot-data',
    transformIndexHtml: (html) =>
      html.replace(
        '<!-- boot-data -->',
        `<script type="application/json" id="boot-data">${json}</script>`
      ),
  };
}

export default defineConfig({
  plugins: [react(), bootData()],
  define: { __APP_VERSION__: JSON.stringify(pkg.version) },
  resolve: {
    alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) },
  },
  // A fixed port the Tauri shell can point its dev URL at.
  server: { port: 5173, strictPort: true, proxy },
  preview: { proxy },
  // The bundle loads from disk in the desktop app, so one chunk of about 1 MB is fine.
  build: { outDir: 'dist', target: 'es2022', chunkSizeWarningLimit: 1200 },
  test: {
    environment: 'node',
    include: ['src/**/*.test.{ts,tsx}'],
    globals: true,
  },
});
