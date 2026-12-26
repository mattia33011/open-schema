import { defineConfig, devices } from '@playwright/test';

export default defineConfig({
  testDir: 'e2e',
  timeout: 20_000,
  use: {
    baseURL: 'http://localhost:5181',
    // Local runs use the system Chrome; CI installs Playwright's Chromium (see .github/workflows).
    ...(process.env.CI ? {} : { channel: 'chrome' }),
    // A full-size desktop window: the whole top bar shows (below 1780 px its less used buttons move to "Altre azioni"; e2e/layout.spec.ts covers the smaller sizes).
    viewport: { width: 1920, height: 1080 },
    // Not macOS on any computer: the app tells it from the user agent, and on macOS draws no window buttons of its own.
    // The tests of e2e/layout.spec.ts under "on macOS" set their own.
    userAgent: devices['Desktop Chrome'].userAgent,
    // The tests read the interface in Italian, chosen as in the app; e2e/lang.spec.ts and layout.spec.ts cover the other languages.
    storageState: { cookies: [], origins: ['http://localhost:5181', 'http://localhost:5182'].map((origin) => ({ origin, localStorage: [{ name: 'lang', value: 'it' }] })) },
    // Motion only adds timing noise to the tests ("element is not stable"); the app turns it off for this setting.
    reducedMotion: 'reduce',
  },
  projects: [
    { name: 'app', testIgnore: /perf\.spec\.ts/ },
    // Performance runs after the app tests (never beside them) on an optimized build (React's development mode is several times slower).
    { name: 'perf', dependencies: ['app'], testMatch: /perf\.spec\.ts/, use: { baseURL: 'http://localhost:5182' } },
  ],
  webServer: [
    { command: 'npm run dev -- --port 5181 --strictPort', url: 'http://localhost:5181', reuseExistingServer: !process.env.CI },
    { command: 'vite build --mode e2e --outDir dist-e2e --emptyOutDir && vite preview --outDir dist-e2e --port 5182 --strictPort', url: 'http://localhost:5182', reuseExistingServer: !process.env.CI, timeout: 180_000 },
  ],
});
