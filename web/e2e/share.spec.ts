import { expect, test, type Page } from '@playwright/test';
import { seedKeys, signIn } from './helpers';

/** Links the seeded key and album through the API; the screens for that are tested elsewhere. */
async function syncLibrary(page: Page) {
	expect((await page.request.delete('/api/immich/key')).ok()).toBe(true);
	const key = await page.request.put('/api/immich/key', { data: { api_key: seedKeys().full } });
	expect((await key.json()).saved).toBe(true);
	const { albums } = await (await page.request.get('/api/immich/albums')).json();
	const album = albums.find((a: { name: string }) => a.name === 'Game Clips');
	await page.request.put('/api/immich/albums', { data: { album_ids: [album.id] } });
	await expect
		.poll(async () => {
			const { account } = await (await page.request.get('/api/immich/account')).json();
			return account.sync.assets;
		})
		.toBe(5);
}

/** The video shows a picture and its clock moves. */
async function expectPlaying(page: Page) {
	const video = page.locator('video');
	await expect
		.poll(() => video.evaluate((v: HTMLVideoElement) => v.videoWidth > 0 && v.readyState >= 2))
		.toBe(true);
	// Muted playback is always allowed to start.
	await video.evaluate((v: HTMLVideoElement) => {
		v.muted = true;
		v.loop = true;
		return v.play();
	});
	await expect
		.poll(() => video.evaluate((v: HTMLVideoElement) => v.currentTime))
		.toBeGreaterThan(0.2);
}

test('play clips, share one, and revoke the link', async ({ page, browser }) => {
	await signIn(page);
	await syncLibrary(page);
	const viewer = page.getByRole('dialog', { name: 'Viewer' });
	const note = page.getByTestId('compatible-note');

	// H.264 plays as captured.
	await page.goto('/?type=video');
	await page.getByTestId('tile').first().click();
	await expectPlaying(page);
	await expect(note).toBeHidden();
	await viewer.getByRole('button', { name: 'Close' }).click();

	// HEVC cannot be shown here, so Immich's copy takes over by itself.
	await page.goto('/?type=video&order=asc');
	await page.getByTestId('tile').first().click();
	await expect(note).toBeVisible();
	await expectPlaying(page);
	await viewer.getByRole('button', { name: 'Original', exact: true }).click();
	await expect(note).toBeVisible();

	const download = await viewer
		.getByRole('link', { name: 'Download original' })
		.getAttribute('href');
	const file = await page.request.get(download!);
	expect(file.headers()['content-disposition']).toContain('clip-hevc.mp4');

	const sharing = viewer.getByRole('region', { name: 'Sharing' });
	await sharing.getByLabel('Link expires after').selectOption('24');
	await sharing.getByRole('button', { name: 'Create link' }).click();
	const url = await sharing.getByLabel('Share link').inputValue();
	expect(url).toContain('/s/');
	await expect(sharing.getByText(/^Expires /)).toBeVisible();

	// Someone who has never signed in.
	const context = await browser.newContext();
	const visitor = await context.newPage();
	await visitor.goto(url);
	await expect(visitor.getByRole('heading', { name: 'Halo 3 clip' })).toBeVisible();
	await expect(visitor.getByRole('button', { name: 'Sign out' })).toHaveCount(0);
	await expectPlaying(visitor);
	await expect(visitor.getByTestId('compatible-note')).toBeVisible();

	// What Discord reads, without running any script.
	const html = await (await context.request.get(url)).text();
	expect(html).toContain('<meta property="og:video:type" content="video/mp4" />');
	const embedded = html.match(/property="og:video" content="([^"]+)"/)![1];
	const part = await context.request.get(embedded, { headers: { range: 'bytes=0-99' } });
	expect(part.status()).toBe(206);
	expect(part.headers()['content-type']).toBe('video/mp4');
	const poster = html.match(/property="og:image" content="([^"]+)"/)![1];
	expect((await context.request.get(poster)).headers()['content-type']).toContain('image/');

	// H.264 is embedded in full quality, straight from the original file.
	const { items } = await (
		await page.request.get('/api/library/assets?type=video&order=desc')
	).json();
	const made = await page.request.post('/api/shares', {
		data: { asset_id: items[0].id, expires_in_hours: 1 }
	});
	const { id, url: direct } = await made.json();
	const tags = await (await context.request.get(direct)).text();
	const full = tags.match(/property="og:video" content="([^"]+)"/)![1];
	expect(full).toBe(`${direct}/original.mp4`);
	const start = await context.request.get(full, { headers: { range: 'bytes=0-99' } });
	expect(start.status()).toBe(206);
	expect(start.headers()['content-type']).toBe('video/mp4');
	await page.request.delete(`/api/shares/${id}`);

	await page.keyboard.press('Escape');
	await page.getByRole('link', { name: 'Shared', exact: true }).click();
	await expect(page.getByTestId('share')).toHaveCount(1);
	await page.getByRole('button', { name: 'Revoke' }).click();
	await expect(page.getByTestId('share')).toHaveCount(0);

	await visitor.reload();
	await expect(visitor.getByRole('alert')).toHaveText('this link does not work any more');
	expect((await context.request.get(embedded)).status()).toBe(404);
	await context.close();
	await page.request.delete('/api/immich/key');
});
