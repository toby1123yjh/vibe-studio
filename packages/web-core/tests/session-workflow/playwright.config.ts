import { defineConfig } from '@playwright/test';
import { fileURLToPath } from 'node:url';

export default defineConfig({
  testDir: '../..',
  testMatch: [
    '**/workflow/model/sessionDraft.test.ts',
    '**/session-workflow/conversation.spec.ts',
  ],
  outputDir: '../../node_modules/.cache/session-workflow/results',
  workers: 1,
  timeout: 60000,
  use: {
    actionTimeout: 6000,
    channel: process.env.CI ? undefined : 'chrome',
    screenshot: 'only-on-failure',
    baseURL: 'http://127.0.0.1:4283',
  },
  webServer: {
    cwd: fileURLToPath(new URL('../../', import.meta.url)),
    command:
      'node node_modules/vite/bin/vite.js --config tests/session-workflow/vite.config.ts --port 4283 --host 127.0.0.1 --strictPort',
    url: 'http://127.0.0.1:4283',
  },
});
