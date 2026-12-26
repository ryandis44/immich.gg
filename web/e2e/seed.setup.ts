// Puts a small game library into the test Immich, through its own API.
import { expect, test } from '@playwright/test';
import { readFileSync, writeFileSync } from 'node:fs';
import { crc32, deflateSync } from 'node:zlib';
import { immich, seedFile } from './seed';

const admin = { email: 'e2e@example.com', password: 'e2e-immich-password', name: 'E2E' };

/** A solid-colour PNG, so that every upload is a different file. */
function png(rgb: [number, number, number], width = 320, height = 180) {
	const chunk = (type: string, data: Buffer) => {
		const body = Buffer.concat([Buffer.from(type), data]);
		const out = Buffer.alloc(body.length + 8);
		out.writeUInt32BE(data.length, 0);
		body.copy(out, 4);
		out.writeUInt32BE(crc32(body), body.length + 4);
		return out;
	};
	const header = Buffer.alloc(13);
	header.writeUInt32BE(width, 0);
	header.writeUInt32BE(height, 4);
	header.set([8, 2, 0, 0, 0], 8);
	const row = Buffer.concat([Buffer.from([0]), Buffer.alloc(width * 3, Buffer.from(rgb))]);
	return Buffer.concat([
		Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
		chunk('IHDR', header),
		chunk('IDAT', deflateSync(Buffer.concat(Array(height).fill(row)))),
		chunk('IEND', Buffer.alloc(0))
	]);
}

test('seed the test Immich', async ({ request }) => {
	test.setTimeout(180_000);
	// Fails harmlessly when the administrator already exists.
	await request.post(`${immich}/api/auth/admin-sign-up`, { data: admin });
	const login = await request.post(`${immich}/api/auth/login`, { data: admin });
	expect(login.ok(), await login.text()).toBe(true);
	const headers = { authorization: `Bearer ${(await login.json()).accessToken}` };

	const call = async (method: 'get' | 'post' | 'put', path: string, data?: unknown) => {
		const response = await request[method](`${immich}/api/${path}`, { headers, data });
		expect(response.ok(), `${path}: ${await response.text()}`).toBe(true);
		return response.json();
	};

	const upload = async (name: string, mimeType: string, buffer: Buffer, taken: string) => {
		const response = await request.post(`${immich}/api/assets`, {
			headers,
			multipart: {
				assetData: { name, mimeType, buffer },
				fileCreatedAt: taken,
				fileModifiedAt: taken
			}
		});
		expect(response.ok(), await response.text()).toBe(true);
		return (await response.json()).id as string;
	};

	const clip = await upload(
		'clip.mp4',
		'video/mp4',
		readFileSync(new URL('./fixtures/clip.mp4', import.meta.url)),
		'2026-03-04T12:00:00.000Z'
	);
	const red = await upload('red.png', 'image/png', png([200, 40, 40]), '2026-02-03T12:00:00.000Z');
	const green = await upload(
		'green.png',
		'image/png',
		png([40, 160, 70]),
		'2025-11-02T12:00:00.000Z'
	);
	const blue = await upload(
		'blue.png',
		'image/png',
		png([40, 80, 200]),
		'2025-10-01T12:00:00.000Z'
	);
	// HEVC, which test browsers cannot decode: Immich transcodes it to H.264.
	const hevc = await upload(
		'clip-hevc.mp4',
		'video/mp4',
		readFileSync(new URL('./fixtures/clip-hevc.mp4', import.meta.url)),
		'2025-09-01T12:00:00.000Z'
	);
	const assets = [clip, red, green, blue, hevc];

	const tags: { id: string; value: string }[] = await call('put', 'tags', {
		tags: ['Video Games/Rocket League', 'Video Games/Halo 3']
	});
	const tag = (value: string, ids: string[]) =>
		call('put', `tags/${tags.find((t) => t.value === value)!.id}/assets`, { ids });
	await tag('Video Games/Rocket League', [clip, red]);
	await tag('Video Games/Halo 3', [green, hevc]);

	const people: { people: { id: string; name: string }[] } = await call('get', 'people');
	if (!people.people.some((p) => p.name === 'Ada')) {
		const person = await call('post', 'people', { name: 'Ada' });
		const face = await request.post(`${immich}/api/faces`, {
			headers,
			data: {
				assetId: red,
				personId: person.id,
				imageWidth: 320,
				imageHeight: 180,
				x: 20,
				y: 20,
				width: 80,
				height: 80
			}
		});
		expect(face.ok(), await face.text()).toBe(true);
	}

	const albums: { albumName: string }[] = await call('get', 'albums');
	if (!albums.some((a) => a.albumName === 'Game Clips')) {
		await call('post', 'albums', { albumName: 'Game Clips', assetIds: assets });
	}

	const key = async (name: string, permissions: string[]) =>
		(await call('post', 'api-keys', { name, permissions })).secret as string;
	const keys = {
		full: await key('immich.gg e2e', [
			'asset.read',
			'asset.view',
			'asset.download',
			'album.read',
			'tag.read',
			'person.read',
			'user.read'
		]),
		weak: await key('too few permissions', ['asset.read', 'album.read'])
	};

	// Immich makes thumbnails in the background.
	for (const id of assets) {
		await expect
			.poll(
				async () =>
					(await request.get(`${immich}/api/assets/${id}/thumbnail`, { headers })).status(),
				{ timeout: 90_000 }
			)
			.toBe(200);
	}
	const size = async (path: string) =>
		(await request.head(`${immich}/api/assets/${hevc}/${path}`, { headers })).headers()[
			'content-length'
		];
	await expect
		.poll(async () => (await size('video/playback')) !== (await size('original')), {
			message: 'Immich has transcoded the HEVC clip',
			timeout: 90_000
		})
		.toBe(true);
	writeFileSync(seedFile, JSON.stringify(keys));
});
