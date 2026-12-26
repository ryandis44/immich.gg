<script lang="ts">
	import { api } from '#lib/api.js';
	import { session } from '#lib/session.svelte.js';
	import SharePanel from '#lib/SharePanel.svelte';
	import Thumb from '#lib/Thumb.svelte';
	import { thumbnailUrl, type Collection } from '#lib/types.js';

	let collections = $state<Collection[] | null>(null);
	let name = $state('');
	let sharing = $state('');
	let error = $state('');

	async function attempt(action: () => Promise<unknown>) {
		error = '';
		try {
			await action();
			collections = (await api<{ collections: Collection[] }>('/api/collections')).collections;
		} catch (e) {
			error = (e as Error).message;
		}
	}

	$effect(() => {
		if (session.user) attempt(async () => {});
	});

	const create = () =>
		attempt(async () => {
			await api('/api/collections', { method: 'POST', body: { name } });
			name = '';
		});

	function rename(collection: Collection) {
		const wanted = prompt('New name', collection.name);
		if (wanted === null) return;
		attempt(() =>
			api(`/api/collections/${collection.id}`, { method: 'PATCH', body: { name: wanted } })
		);
	}

	function remove(collection: Collection) {
		if (!confirm(`Delete "${collection.name}" and its public links? Your clips stay.`)) return;
		attempt(() => api(`/api/collections/${collection.id}`, { method: 'DELETE' }));
	}
</script>

<h1 class="mb-4 text-2xl font-black">Collections</h1>
{#if !session.user}
	<a class="btn-primary" href="/api/auth/login?return_to=/collections" data-sveltekit-reload>
		Sign in
	</a>
{:else}
	<form
		class="mb-4 flex max-w-md gap-2"
		onsubmit={(event) => {
			event.preventDefault();
			create();
		}}
	>
		<input
			class="field min-w-0 flex-1"
			aria-label="Collection name"
			placeholder="Best of 2026"
			maxlength="100"
			required
			bind:value={name}
		/>
		<button class="btn-primary">Create</button>
	</form>
	{#if error}<p class="mb-3 text-rose-400" role="alert">{error}</p>{/if}
	{#if !collections}
		<p class="text-slate-400">Loading…</p>
	{:else}
		<ul class="grid items-start gap-3 sm:grid-cols-2 lg:grid-cols-3">
			{#each collections as collection (collection.id)}
				<li class="overflow-hidden rounded-xl border border-line bg-panel" data-testid="collection">
					<a class="block aspect-video bg-line" href={`/?collection=${collection.id}`}>
						{#if collection.cover_id && collection.cover_version}
							<Thumb src={thumbnailUrl(collection.cover_id, collection.cover_version)} />
						{/if}
					</a>
					<div class="space-y-2 p-3">
						<a class="block truncate font-bold" href={`/?collection=${collection.id}`}>
							{collection.name}
						</a>
						<p class="text-xs text-slate-400">
							{collection.count}
							{collection.count === 1 ? 'item' : 'items'}
						</p>
						<div class="flex gap-2">
							<button
								class="btn-quiet flex-1"
								aria-expanded={sharing === collection.id}
								onclick={() => (sharing = sharing === collection.id ? '' : collection.id)}
							>
								Share
							</button>
							<button class="btn-quiet flex-1" onclick={() => rename(collection)}>Rename</button>
							<button class="btn-quiet flex-1 text-rose-400" onclick={() => remove(collection)}>
								Delete
							</button>
						</div>
						{#if sharing === collection.id}
							<SharePanel target={{ collection_id: collection.id }} />
						{/if}
					</div>
				</li>
			{:else}
				<li class="panel col-span-full text-slate-300">
					No collections yet. Create one here, or from any item in your library.
				</li>
			{/each}
		</ul>
	{/if}
{/if}
