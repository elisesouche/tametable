import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// In dev, the Rust server runs on :7700 (`tametable serve <vault>`).
const api = 'http://127.0.0.1:7700';

export default defineConfig({
  plugins: [svelte()],
  server: {
    proxy: {
      '/api': api,
      '/files': api,
      '/books': api,
      '/ws': { target: api, ws: true },
    },
  },
  test: { include: ['src/**/*.test.ts'] },
});
