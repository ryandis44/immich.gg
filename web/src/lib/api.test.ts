import { afterEach, describe, expect, it, vi } from 'vitest';
import { api, ApiError } from './api';

const respond = (status: number, body: string) => {
	const fetch = vi.fn().mockResolvedValue(new Response(body, { status }));
	vi.stubGlobal('fetch', fetch);
	return fetch;
};

afterEach(() => vi.unstubAllGlobals());

describe('api', () => {
	it('sends JSON and returns the parsed body', async () => {
		const fetch = respond(200, '{"ok":true}');
		await expect(api('/api/x', { method: 'POST', body: { a: 1 } })).resolves.toEqual({ ok: true });
		expect(fetch).toHaveBeenCalledWith('/api/x', {
			method: 'POST',
			headers: { 'content-type': 'application/json' },
			body: '{"a":1}'
		});
	});

	it('surfaces the server message', async () => {
		respond(401, '{"error":"wrong setup token"}');
		await expect(api('/api/x')).rejects.toEqual(new ApiError(401, 'wrong setup token'));
	});

	it('copes with a non-JSON failure', async () => {
		respond(502, '<html>bad gateway</html>');
		await expect(api('/api/x')).rejects.toThrow('request failed (502)');
	});
});
