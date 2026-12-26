<script lang="ts">
	import { page } from '$app/state';
	import { api } from '#lib/api.js';
	import SharedView from '#lib/SharedView.svelte';
	import Thumb from '#lib/Thumb.svelte';
	import type { SharedCollection, SharedItem } from '#lib/types.js';

	const token = $derived(page.params.token);
	const base = $derived(`/s/${token}`);

	let shared = $state<SharedItem | SharedCollection | null>(null);
	let chosen = $state('');
	let error = $state('');

	$effect(() => {
		api<SharedItem | SharedCollection>(`/api/share/${token}`)
			.then((result) => (shared = result))
			.catch((e: Error) => (error = e.message));
	});

	const current = $derived(
		shared?.kind === 'collection'
			? (shared.items.find((item) => item.id === chosen) ?? shared.items[0])
			: null
	);
</script>

<svelte:head>
	<meta name="robots" content="noindex" />
	{#if shared}<title>{shared.title}</title>{/if}
</svelte:head>

{#if error}
	<div class="panel mx-auto mt-10 max-w-md text-center">
		<p role="alert">{error}</p>
	</div>
{:else if shared?.kind === 'collection'}
	<h1 class="mb-3 text-2xl font-black">{shared.title}</h1>
	{#if current}
		{#key current.id}
			<SharedView item={current} base={`${base}/${current.id}`} />
		{/key}
		<ul class="mt-4 grid grid-cols-2 gap-2 sm:grid-cols-3 lg:grid-cols-5">
			{#each shared.items as item (item.id)}
				<li>
					<button
						class="relative block aspect-video w-full cursor-pointer overflow-hidden rounded-xl border border-line hover:border-accent"
						class:border-accent={item.id === current.id}
						aria-pressed={item.id === current.id}
						aria-label={item.title}
						data-testid="shared-tile"
						onclick={() => (chosen = item.id ?? '')}
					>
						<Thumb src={`${base}/${item.id}/thumb.jpg`} />
						<span
							class="absolute inset-x-0 bottom-0 truncate bg-linear-to-t from-black/85 px-2 pt-4 pb-1 text-left text-xs font-semibold"
						>
							{item.kind === 'video' ? '▶ ' : ''}{item.title}
						</span>
					</button>
				</li>
			{/each}
		</ul>
	{:else}
		<p class="panel text-slate-300">There is nothing in this collection at the moment.</p>
	{/if}
{:else if shared}
	<SharedView item={shared} {base} />
{:else}
	<p class="text-slate-400">Loading…</p>
{/if}
