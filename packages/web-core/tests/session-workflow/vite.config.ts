import { resolve } from 'node:path';
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig({
  root: resolve('tests/session-workflow'),
  cacheDir: resolve('node_modules/.cache/session-workflow/vite'),
  plugins: [react()],
  resolve: {
    alias: {
      '@': resolve('src'),
      shared: resolve('../../shared'),
    },
  },
  css: { postcss: resolve('../local-web') },
  server: { fs: { allow: [resolve('../..')] } },
});
