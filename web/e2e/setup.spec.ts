import { expect, test } from '@playwright/test';

const token = process.env.SETUP_TOKEN ?? 'e2e-setup-token-0000';

// Addresses of the services in deploy/compose, as the container and the browser see them.
const values: Record<string, string> = {
	KEYCLOAK_URL: 'http://localhost:8081',
	KEYCLOAK_INTERNAL_URL: 'http://keycloak:8080',
	KEYCLOAK_REALM: 'immichgg',
	KEYCLOAK_CLIENT_ID: 'immich.gg',
	KEYCLOAK_CLIENT_SECRET: 'change-this-client-secret',
	VALKEY_HOST: 'valkey',
	VALKEY_USERNAME: 'immichgg',
	VALKEY_PASSWORD: 'valkey-app',
	IMMICH_URL: 'http://immich-server:2283'
};

test('a fresh instance is set up through the wizard', async ({ page }) => {
	await page.goto('/');
	await expect(page).toHaveURL(/\/setup$/);

	await page.getByLabel('Setup token').fill('wrong-token-00000');
	await page.getByRole('button', { name: 'Continue' }).click();
	await expect(page.getByRole('alert')).toHaveText('wrong setup token');

	await page.getByLabel('Setup token').fill(token);
	await page.getByRole('button', { name: 'Continue' }).click();
	for (const [name, value] of Object.entries(values)) {
		await page.locator(`input[name="${name}"]`).fill(value);
	}

	const checks = page.getByRole('list', { name: 'Connection checks' });
	await page.getByRole('button', { name: 'Test connections' }).click();
	await expect(checks.getByText('Connected, read and write allowed')).toBeVisible();
	await expect(checks.getByText('client credentials accepted')).toBeVisible();
	await expect(checks.getByText(/Immich 4\./)).toBeVisible();

	await page.getByRole('button', { name: 'Save' }).click();
	await expect(page.getByRole('link', { name: 'Sign in' })).toBeVisible();
});
