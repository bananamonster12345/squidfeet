import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [react(), tailwindcss()],
  // The content security policy refuses data: fonts, so small files are not inlined.
  build: { assetsInlineLimit: 0 },
  // PUBLIC_URL must match this port during development. See docs/setup.md.
  server: { port: 8601, strictPort: true, proxy: { '/api': { target: 'http://127.0.0.1:8600', changeOrigin: false } } },
});
