import { describe, expect, it } from 'vitest';
import { readFilters, writeFilters } from './query';

describe('library filters', () => {
	it('round-trips through the address bar', () => {
		const query = 'game=Halo+3&person=abc&type=video&year=2026&collection=c1&order=asc';
		expect(writeFilters(readFilters(new URLSearchParams(query))).toString()).toBe(query);
	});

	it('ignores nonsense and leaves defaults out', () => {
		const filters = readFilters(new URLSearchParams('type=audio&year=x&order=sideways&item=1'));
		expect(writeFilters(filters).toString()).toBe('');
	});
});
