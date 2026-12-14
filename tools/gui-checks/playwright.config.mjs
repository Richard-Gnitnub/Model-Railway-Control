import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  timeout: 45000,
  workers: 2,
  reporter: 'list',
  outputDir: '../../target/gui-checks',
  use: {
    browserName: 'chromium',
    channel: 'chromium',
    launchOptions: {
      ignoreDefaultArgs: ['--hide-scrollbars'],
      args: ['--no-proxy-server'],
    },
    trace: 'retain-on-failure',
  },
});
