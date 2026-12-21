import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:1421';

export default defineConfig({
  testDir: './tests/browser',
  // Existing regression scenarios explicitly target the Simplified Chinese UI; locale tests override this per context.
  use: { baseURL, locale: 'zh-CN', screenshot: 'only-on-failure' },
  projects: [
    { name: 'chromium', use: { browserName: 'chromium' } },
    { name: 'webkit', use: { browserName: 'webkit' } },
  ],
  webServer: {
    command: 'npm run dev -- --port 1421',
    url: baseURL,
    reuseExistingServer: false,
  },
});
