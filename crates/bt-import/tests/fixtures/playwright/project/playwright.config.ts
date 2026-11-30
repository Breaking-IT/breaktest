import { defineConfig, devices } from '@playwright/test';

export default defineConfig({
  testDir: './tests',
  fullyParallel: true,
  workers: process.env.CI ? 2 : 4,
  retries: 1,
  reporter: 'html',
  use: {
    baseURL: process.env.BASE_URL ?? 'https://shop.example.test',
    trace: 'on-first-retry',
    actionTimeout: 10000,
  },
  projects: [
    { name: 'setup', testMatch: /.*\.setup\.ts/ },
    {
      name: 'chromium',
      use: { ...devices['Desktop Chrome'], locale: 'en-GB' },
      dependencies: ['setup'],
    },
    {
      name: 'mobile',
      use: { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true },
      dependencies: ['setup'],
    },
  ],
});
