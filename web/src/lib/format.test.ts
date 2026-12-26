import { describe, expect, it } from 'vitest';
import { bytes, duration, expiry, monthLabel } from './format';

describe('format', () => {
	it('writes durations like a player', () => {
		expect(duration(31_733)).toBe('0:32');
		expect(duration(605_000)).toBe('10:05');
		expect(duration(3_723_000)).toBe('1:02:03');
	});

	it('writes sizes', () => {
		expect(bytes(0)).toBe('0 B');
		expect(bytes(9_560_997)).toBe('9.6 MB');
		expect(bytes(5_023_600_000)).toBe('5.0 GB');
	});

	it('does not shift the capture month into the viewer time zone', () => {
		expect(monthLabel('2026-12-31T23:59:00Z')).toContain('2026');
	});
});

describe('expiry', () => {
	it('says whether a link still works', () => {
		expect(expiry({ expires_at: null })).toBe('Never expires');
		expect(expiry({ expires_at: '2030-01-01T00:00:00Z' })).toMatch(/^Expires /);
		expect(expiry({ expires_at: '2020-01-01T00:00:00Z', expired: true })).toMatch(/^Expired /);
	});
});
