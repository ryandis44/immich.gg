export interface User {
	id: string;
	username: string;
	display_name: string | null;
	email: string | null;
	role: 'admin' | 'user';
}

export interface Field {
	key: string;
	kind: 'text' | 'secret' | 'url' | 'int' | 'bool';
	required: boolean;
	group: string;
	label: string;
	help: string;
	value: string;
	is_set: boolean;
	locked: boolean;
}

export interface Check {
	name: string;
	ok: boolean;
	detail: string;
}

export class ApiError extends Error {
	constructor(
		readonly status: number,
		message: string
	) {
		super(message);
	}
}

export async function api<T>(
	path: string,
	{
		method = 'GET',
		body,
		headers = {}
	}: { method?: string; body?: unknown; headers?: Record<string, string> } = {}
): Promise<T> {
	const response = await fetch(path, {
		method,
		headers: body === undefined ? headers : { 'content-type': 'application/json', ...headers },
		body: body === undefined ? undefined : JSON.stringify(body)
	});
	const data = await response.json().catch(() => null);
	if (!response.ok) {
		throw new ApiError(response.status, data?.error ?? `request failed (${response.status})`);
	}
	return data as T;
}
