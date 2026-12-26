import { defineConfig, devices } from '@playwright/test';

export default defineConfig({
	testDir: 'e2e',
	// The tests share one instance and build on each other: setup first.
	workers: 1,
	forbidOnly: !!process.env.CI,
	retries: 0,
	reporter: process.env.CI ? [['list'], ['html', { open: 'never' }]] : 'list',
	use: {
		baseURL: process.env.E2E_BASE_URL ?? 'http://localhost:8080',
		trace: 'retain-on-failure',
		screenshot: 'only-on-failure'
	},
	projects: [
		{ name: 'setup', testMatch: /setup\.spec\.ts/, use: devices['Desktop Chrome'] },
		{
			name: 'desktop',
			testMatch: /auth\.spec\.ts/,
			dependencies: ['setup'],
			use: devices['Desktop Chrome']
		},
		{
			name: 'mobile',
			testMatch: /auth\.spec\.ts/,
			dependencies: ['setup'],
			use: devices['Pixel 7']
		},
		// Fills the test Immich; the library tests then link to it.
		{ name: 'seed', testMatch: /seed\.setup\.ts/, dependencies: ['setup'] },
		{
			name: 'library-desktop',
			testMatch: /(library|share)\.spec\.ts/,
			dependencies: ['seed'],
			// Real Chrome: unlike Playwright's Chromium it has the H.264 and AAC decoders.
			use: { ...devices['Desktop Chrome'], channel: 'chrome' }
		},
		{
			name: 'library-mobile',
			testMatch: /(library|share)\.spec\.ts/,
			dependencies: ['seed'],
			use: { ...devices['Pixel 7'], channel: 'chrome' }
		}
	]
});
