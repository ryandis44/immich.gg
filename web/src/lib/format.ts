export function duration(ms: number): string {
	const total = Math.round(ms / 1000);
	const [h, m, s] = [Math.floor(total / 3600), Math.floor(total / 60) % 60, total % 60];
	const two = (n: number) => String(n).padStart(2, '0');
	return h ? `${h}:${two(m)}:${two(s)}` : `${m}:${two(s)}`;
}

export function bytes(size: number): string {
	const units = ['B', 'KB', 'MB', 'GB', 'TB'];
	const unit = Math.min(units.length - 1, Math.max(0, Math.floor(Math.log10(size) / 3)));
	return `${(size / 1000 ** unit).toFixed(unit ? 1 : 0)} ${units[unit]}`;
}

// Capture times are wall-clock times carried as UTC, so they are always formatted in UTC.
export const monthLabel = (iso: string) =>
	new Date(iso).toLocaleDateString(undefined, { month: 'long', year: 'numeric', timeZone: 'UTC' });

export const dateTime = (iso: string) =>
	new Date(iso).toLocaleString(undefined, {
		dateStyle: 'medium',
		timeStyle: 'short',
		timeZone: 'UTC'
	});

/** A real moment (not a capture time), in the viewer's own time zone. */
export const instant = (iso: string) =>
	new Date(iso).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });

export function expiry(share: { expires_at: string | null; expired?: boolean }): string {
	if (!share.expires_at) return 'Never expires';
	return `${share.expired ? 'Expired' : 'Expires'} ${instant(share.expires_at)}`;
}
