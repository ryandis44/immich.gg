<script lang="ts">
	import { api } from '#lib/api.js';
	import CopyLink from '#lib/CopyLink.svelte';
	import { expiry } from '#lib/format.js';
	import { session } from '#lib/session.svelte.js';
	import Thumb from '#lib/Thumb.svelte';
	import { thumbnailUrl, type Share } from '#lib/types.js';

	let shares = $state<Share[] | null>(null);
	let error = $state('');

	async function load() {
		try {
			shares = (await api<{ shares: Share[] }>('/api/shares')).shares;
		} catch (e) {
			error = (e as Error).message;
		}
	}

	async function revoke(id: string) {
		try {
			await api(`/api/shares/${id}`, { method: 'DELETE' });
		} catch (e) {
			error = (e as Error).message;
		}
		await load();
	}

	$effect(() => {
		if (session.user) load();
	});
</script>

<div class="mx-auto max-w-3xl">
	<h1 class="mb-4 text-2xl font-black">Shared links</h1>
	{#if !session.user}
		<a class="btn-primary" href="/api/auth/login?return_to=/shares" data-sveltekit-reload>
			Sign in
		</a>
	{:else if error}
		<p class="text-rose-400" role="alert">{error}</p>
	{:else if !shares}
		<p class="text-slate-400">Loading…</p>
	{:else}
		<ul class="space-y-3">
			{#each shares as share (share.id)}
				<li class="panel flex flex-col gap-3 sm:flex-row" data-testid="share">
					<span class="block aspect-video w-full shrink-0 overflow-hidden rounded-lg sm:w-40">
						{#if share.cover_id && share.version}
							<Thumb src={thumbnailUrl(share.cover_id, share.version)} />
						{:else}
							<span class="block size-full bg-line"></span>
						{/if}
					</span>
					<div class="min-w-0 flex-1 space-y-2">
						<p class="truncate font-bold">
							{share.collection_id ? 'Collection: ' : ''}{share.name ||
								share.games.join(', ') ||
								'No game'}
						</p>
						<p
							class="text-xs"
							class:text-rose-400={share.expired}
							class:text-slate-400={!share.expired}
						>
							{expiry(share)}
							{#if share.unavailable}
								· {share.collection_id ? 'nothing' : 'not'} in your library, so the link shows nothing
							{/if}
						</p>
						<CopyLink url={share.url} />
						<button class="btn-quiet text-rose-400" onclick={() => revoke(share.id)}>Revoke</button>
					</div>
				</li>
			{:else}
				<li class="panel text-slate-300">
					Nothing shared. Open an item or a collection and create a link.
				</li>
			{/each}
		</ul>
	{/if}
</div>
