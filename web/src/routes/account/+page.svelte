<script lang="ts">
	import { onMount } from 'svelte';
	import { api } from '#lib/api.js';
	import { dateTime } from '#lib/format.js';
	import Permissions from '#lib/Permissions.svelte';
	import { session } from '#lib/session.svelte.js';
	import type { Account, Album, Permission } from '#lib/types.js';

	let account = $state<Account | null>(null);
	let albums = $state<Album[]>([]);
	let selected = $state<string[]>([]);
	let key = $state('');
	let checked = $state<Permission[] | null>(null);
	let message = $state('');
	let error = $state('');
	let busy = $state(false);

	const permissions = $derived(checked ?? account?.permissions);
	const syncing = $derived(!!account && (account.sync.running || account.sync.pending));

	async function refresh() {
		account = (await api<{ account: Account | null }>('/api/immich/account')).account;
	}

	async function loadAlbums() {
		albums = account ? (await api<{ albums: Album[] }>('/api/immich/albums')).albums : [];
		selected = account?.albums.map((a) => a.id) ?? [];
	}

	/** Runs an action, showing what went wrong. */
	async function attempt(action: () => Promise<void>) {
		busy = true;
		error = '';
		message = '';
		try {
			await action();
		} catch (e) {
			error = (e as Error).message;
		} finally {
			busy = false;
		}
	}

	const test = () =>
		attempt(async () => {
			const result = await api<{ permissions: Permission[]; ok: boolean }>('/api/immich/key/test', {
				method: 'POST',
				body: { api_key: key }
			});
			checked = result.permissions;
			message = result.ok
				? 'All required permissions are granted.'
				: 'Some permissions are missing.';
		});

	const save = () =>
		attempt(async () => {
			const result = await api<{ permissions: Permission[]; saved: boolean }>('/api/immich/key', {
				method: 'PUT',
				body: { api_key: key }
			});
			checked = result.permissions;
			if (!result.saved) {
				error = 'The key was not saved: required permissions are missing.';
				return;
			}
			key = '';
			checked = null;
			message = 'API key saved.';
			await refresh();
			await loadAlbums();
		});

	const unlink = () =>
		attempt(async () => {
			if (
				!confirm(
					'Unlink the key? Your synced library and share links are removed; Immich is not touched.'
				)
			)
				return;
			await api('/api/immich/key', { method: 'DELETE' });
			checked = null;
			await refresh();
			await loadAlbums();
		});

	const saveAlbums = () =>
		attempt(async () => {
			await api('/api/immich/albums', { method: 'PUT', body: { album_ids: selected } });
			message = 'Albums saved. Syncing now.';
			await refresh();
		});

	const sync = () =>
		attempt(async () => {
			await api('/api/immich/sync', { method: 'POST' });
			await refresh();
		});

	onMount(() => {
		if (session.user) {
			attempt(async () => {
				await refresh();
				await loadAlbums();
			});
		}
		const poll = setInterval(() => syncing && refresh().catch(() => {}), 1500);
		return () => clearInterval(poll);
	});
</script>

{#if !session.user}
	<div class="panel">
		<a class="btn-primary" href="/api/auth/login?return_to=/account" data-sveltekit-reload>
			Sign in
		</a>
	</div>
{:else}
	<div class="mx-auto max-w-2xl space-y-5">
		<h1 class="text-2xl font-black">Immich account</h1>
		{#if message}<p class="text-sm text-emerald-400" role="status">{message}</p>{/if}
		{#if error}<p class="text-sm text-rose-400" role="alert">{error}</p>{/if}

		<section class="panel space-y-4">
			<h2 class="text-lg font-bold">API key</h2>
			{#if account}
				<p class="text-sm text-slate-300">
					Linked key <strong>{account.key_name}</strong>
					{#if account.immich_user}of {account.immich_user}{/if}
				</p>
			{:else}
				<p class="text-sm text-slate-300">
					In Immich, open Account settings, then API keys, and create a key with the permissions
					below.
				</p>
			{/if}
			<label class="block">
				<span class="mb-1 block text-sm font-medium">
					{account ? 'Replace with another key' : 'Your Immich API key'}
				</span>
				<input
					class="field"
					type="password"
					autocomplete="new-password"
					spellcheck="false"
					bind:value={key}
				/>
			</label>
			{#if permissions}
				<Permissions {permissions} />
			{:else}
				<p class="text-sm text-slate-400">
					Needed: <code>asset.read</code>, <code>asset.view</code>, <code>asset.download</code>,
					<code>album.read</code>, <code>tag.read</code>, <code>person.read</code>. Optional:
					<code>user.read</code>.
				</p>
			{/if}
			<div class="flex flex-col gap-2 sm:flex-row">
				<button class="btn-quiet" disabled={busy || (!key && !account)} onclick={test}>
					Test key
				</button>
				<button class="btn-primary" disabled={busy || !key} onclick={save}>Save key</button>
				{#if account}
					<button class="btn-quiet sm:ml-auto" disabled={busy} onclick={unlink}>Unlink</button>
				{/if}
			</div>
		</section>

		{#if account}
			<section class="panel space-y-3">
				<h2 class="text-lg font-bold">Albums</h2>
				<p class="text-sm text-slate-400">Only what is in these albums appears in immich.gg.</p>
				<ul class="max-h-72 space-y-1 overflow-y-auto">
					{#each albums as album (album.id)}
						<li>
							<label class="flex min-h-11 cursor-pointer items-center gap-3">
								<input
									class="size-5 accent-accent"
									type="checkbox"
									value={album.id}
									bind:group={selected}
								/>
								<span class="min-w-0 flex-1 truncate">{album.name}</span>
								<span class="text-xs text-slate-400">
									{album.asset_count} items{album.shared ? ' · shared' : ''}
								</span>
							</label>
						</li>
					{:else}
						<li class="text-sm text-slate-400">This key sees no albums.</li>
					{/each}
				</ul>
				<button class="btn-primary" disabled={busy} onclick={saveAlbums}>Save albums</button>
			</section>

			<section class="panel space-y-3">
				<h2 class="text-lg font-bold">Sync</h2>
				<p class="text-sm text-slate-300" data-testid="sync-status">
					{#if syncing}
						Syncing…
					{:else if account.sync.synced_at}
						{account.sync.assets} items, last synced {dateTime(account.sync.synced_at)} UTC
					{:else}
						Not synced yet
					{/if}
				</p>
				{#if account.sync.error}
					<p class="text-sm text-rose-400">Last sync failed: {account.sync.error}</p>
				{/if}
				<div class="flex flex-col gap-2 sm:flex-row">
					<button class="btn-quiet" disabled={busy || syncing} onclick={sync}>Sync now</button>
					<a class="btn-primary" href="/">Open library</a>
				</div>
			</section>
		{/if}
	</div>
{/if}
