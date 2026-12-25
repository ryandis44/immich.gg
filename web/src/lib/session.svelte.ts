import { api, ApiError, type User } from './api';

export const session = $state<{
	ready: boolean;
	setupRequired: boolean;
	user: User | null;
	error: string;
}>({ ready: false, setupRequired: false, user: null, error: '' });

export async function loadSession() {
	session.error = '';
	try {
		session.setupRequired = (await api<{ required: boolean }>('/api/setup/status')).required;
		session.user = session.setupRequired ? null : await api<User>('/api/auth/me');
	} catch (e) {
		session.user = null;
		if (!(e instanceof ApiError && e.status === 401)) session.error = (e as Error).message;
	}
	session.ready = true;
}

export async function signOut() {
	const { redirect } = await api<{ redirect: string }>('/api/auth/logout', { method: 'POST' });
	window.location.href = redirect;
}
