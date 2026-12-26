import { defineConfig } from '@playwright/test';

// Another port lets two halves of the tests run at the same time.
const PORT = Number(process.env['E2E_PORT'] ?? 4311);

export default defineConfig({
  testDir: './e2e',
  outputDir: './test-results',
  // One mock server with one state, so tests run one after another.
  workers: 1,
  reporter: 'list',
  timeout: 30_000,
  use: {
    baseURL: `http://localhost:${PORT}`,
    channel: 'chrome',
    headless: true,
    viewport: { width: 1366, height: 768 },
  },
  webServer: {
    command: 'node e2e/mock/server.ts',
    env: { PORT: String(PORT) },
    url: `http://localhost:${PORT}/login`,
    reuseExistingServer: false,
  },
});
