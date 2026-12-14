import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';

// The dev server proxies /api to the mock so the app always talks to a
// same-origin contract, exactly like the built app served by `skillgen serve`.
const mockPort = process.env.PORT ?? '8787';

export default defineConfig({
  plugins: [react()],
  build: {
    target: 'es2022',
    // Everything is served from the binary itself: no CDN, no external assets.
    assetsInlineLimit: 4096,
  },
  server: {
    port: 5173,
    proxy: {
      '/api': {
        target: `http://127.0.0.1:${mockPort}`,
        changeOrigin: true,
      },
    },
  },
  test: {
    environment: 'jsdom',
    globals: true,
    setupFiles: ['./src/test/setup.ts'],
    css: false,
    restoreMocks: true,
    include: ['src/**/*.test.{ts,tsx}'],
  },
});
