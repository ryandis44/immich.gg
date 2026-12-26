<script lang="ts">
	import { api } from './api';
	import CopyLink from './CopyLink.svelte';
	import { expiry } from './format';
	import type { Share } from './types';

	let { target }: { target: { asset_id: string } | { collection_id: string } } = $props();
	const query = $derived(new URLSearchParams(target).toString());

	const choices = [
		['1', '1 hour'],
		['24', '1 day'],
		['168', '7 days'],
		['720', '30 days'],
		['', 'Never']
	];

	let shares = $state<Share[]>([]);
	let hours = $state('168');
	let error = $state('');

	async function attempt(action: () => Promise<unknown>) {
		error = '';
		const wanted = query;
		try {
			await action();
			const result = await api<{ shares: Share[] }>(`/api/shares?${wanted}`);
			if (wanted === query) shares = result.shares;
		} catch (e) {
			error = (e as Error).message;
		}
	}

	$effect(() => {
		void query;
		shares = [];
		attempt(async () => {});
	});

	const create = () =>
		attempt(() =>
			api('/api/shares', {
				method: 'POST',
				body: { ...target, expires_in_hours: hours ? Number(hours) : null }
			})
		);

	const revoke = (id: string) => attempt(() => api(`/api/shares/${id}`, { method: 'DELETE' }));
</script>

<section class="space-y-2" aria-label="Sharing">
	<h3 class="text-xs font-semibold text-slate-400 uppercase">Public link</h3>
	<div class="flex gap-2">
		<select class="field" aria-label="Link expires after" bind:value={hours}>
			{#each choices as [value, label] (value)}
				<option {value}>{label}</option>
			{/each}
		</select>
		<button class="btn-primary shrink-0" onclick={create}>Create link</button>
	</div>
	<p class="text-xs text-slate-400">
		{#if 'asset_id' in target}
			Anyone with the link can watch and download the original file, without signing in.
		{:else}
			Anyone with the link can watch and download the originals of everything in this collection,
			including what you add later.
		{/if}
	</p>
	{#if error}<p class="text-sm text-rose-400" role="alert">{error}</p>{/if}
	<ul class="space-y-3">
		{#each shares as share (share.id)}
			<li class="space-y-1">
				<CopyLink url={share.url} />
				<div class="flex items-center justify-between text-xs text-slate-400">
					<span>{expiry(share)}</span>
					<button
						class="min-h-8 cursor-pointer px-2 font-semibold text-rose-400"
						onclick={() => revoke(share.id)}
					>
						Revoke
					</button>
				</div>
			</li>
		{/each}
	</ul>
</section>
