import { expect, test, type Page } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { seedFile } from './seed';

const password = process.env.DEMO_PASSWORD ?? 'demo';

async function signIn(page: Page) {
	await page.goto('/');
	await page.getByRole('link', { name: 'Sign in' }).click();
	await page.locator('#username').fill('admin');
	await page.locator('#password').fill(password);
	await page.locator('#kc-login').click();
	await expect(page.getByRole('button', { name: 'Sign out' })).toBeVisible();
}

test('link a key, choose an album and browse the synced library', async ({ page }) => {
	const keys: { full: string; weak: string } = JSON.parse(readFileSync(seedFile, 'utf8'));
	await signIn(page);
	// A clean slate, whatever an earlier run left behind.
	expect((await page.request.delete('/api/immich/key')).ok()).toBe(true);

	await page.goto('/account');
	const permission = (name: string) =>
		page.getByRole('list', { name: 'Permissions' }).getByRole('listitem').filter({ hasText: name });
	const input = page.locator('input[type="password"]');

	await input.fill(keys.weak);
	await page.getByRole('button', { name: 'Test key' }).click();
	await expect(permission('asset.read')).toHaveAttribute('data-granted', 'true');
	await expect(permission('asset.view')).toHaveAttribute('data-granted', 'false');
	await expect(permission('tag.read')).toHaveAttribute('data-granted', 'false');
	await page.getByRole('button', { name: 'Save key' }).click();
	await expect(page.getByRole('alert')).toContainText('not saved');

	await input.fill(keys.full);
	await page.getByRole('button', { name: 'Save key' }).click();
	await expect(page.getByRole('status')).toHaveText('API key saved.');
	await expect(permission('asset.download')).toHaveAttribute('data-granted', 'true');

	await page.getByRole('checkbox', { name: /Game Clips/ }).check();
	await page.getByRole('button', { name: 'Save albums' }).click();
	await expect(page.getByTestId('sync-status')).toContainText('4 items', { timeout: 30_000 });

	await page.getByRole('link', { name: 'Open library' }).click();
	const tiles = page.getByTestId('tile');
	await expect(tiles).toHaveCount(4);
	// The pictures really arrive from Immich through immich.gg.
	await expect
		.poll(() =>
			tiles
				.first()
				.locator('img')
				.evaluate((img: HTMLImageElement) => img.naturalWidth)
		)
		.toBeGreaterThan(0);

	await page.getByLabel('Game').selectOption('Rocket League');
	await expect(tiles).toHaveCount(2);
	await expect(page).toHaveURL(/game=Rocket/);
	await page.getByRole('button', { name: 'Clips', exact: true }).click();
	await expect(tiles).toHaveCount(1);

	await tiles.first().click();
	const viewer = page.getByRole('dialog', { name: 'Viewer' });
	await expect(viewer.getByRole('button', { name: 'Rocket League' })).toBeVisible();
	await page.goBack();
	await expect(viewer).toBeHidden();

	await page.goto('/');
	await tiles.first().click();
	await page.keyboard.press('ArrowRight');
	await expect(viewer.getByText('red.png')).toBeVisible();
	await viewer.getByRole('button', { name: 'Ada' }).click();
	await expect(viewer).toBeHidden();
	await expect(page).toHaveURL(/person=/);
	await expect(tiles).toHaveCount(1);

	await page.getByRole('link', { name: 'Games' }).click();
	await page.getByRole('link', { name: /Halo 3/ }).click();
	await expect(tiles).toHaveCount(1);
	expect(
		await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth),
		'no sideways scrolling'
	).toBe(true);

	page.on('dialog', (dialog) => dialog.accept());
	await page.getByRole('link', { name: 'Account' }).click();
	await page.getByRole('button', { name: 'Unlink' }).click();
	await expect(page.getByRole('button', { name: 'Unlink' })).toHaveCount(0);
});
