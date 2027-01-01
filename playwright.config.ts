import { defineConfig } from '@playwright/test'

export default defineConfig({
  outputDir: './build/test-results',
  testDir: './tests',
  testMatch: '**/*.spec.ts',
  use: { channel: 'chrome', viewport: { width: 1280, height: 800 } },
})
