<script lang="ts">
	import { untrack } from 'svelte';
	import { api } from './api';
	import type { Collection, Detail } from './types';

	interface Props {
		detail: Detail;
		onchange: (update: Partial<Detail>) => void;
	}

	let { detail, onchange }: Props = $props();

	let title = $state(untrack(() => detail.title ?? ''));
	let description = $state(untrack(() => detail.description ?? ''));
	let collections = $state<Collection[]>([]);
	let name = $state('');
	let saved = $state(false);
	let error = $state('');

	async function attempt(action: () => Promise<unknown>) {
		error = '';
		saved = false;
		try {
			await action();
		} catch (e) {
			error = (e as Error).message;
		}
	}

	const load = async () => {
		collections = (await api<{ collections: Collection[] }>('/api/collections')).collections;
	};

	$effect(() => {
		untrack(() => attempt(load));
	});

	const save = () =>
		attempt(async () => {
			await api(`/api/library/assets/${detail.id}/title`, {
				method: 'PUT',
				body: { title, description }
			});
			saved = true;
			onchange({ title: title.trim() || null, description: description.trim() || null });
		});

	async function put(collection: string, member: boolean) {
		await api(`/api/collections/${collection}/items/${detail.id}`, {
			method: member ? 'PUT' : 'DELETE'
		});
		const others = detail.collections.filter((id) => id !== collection);
		onchange({ collections: member ? [...others, collection] : others });
	}

	const create = () =>
		attempt(async () => {
			const made = await api<{ id: string }>('/api/collections', {
				method: 'POST',
				body: { name }
			});
			name = '';
			await put(made.id, true);
			await load();
		});
</script>

<section class="space-y-2" aria-label="Title and description">
	<h3 class="text-xs font-semibold text-slate-400 uppercase">Your title</h3>
	<form
		class="space-y-2"
		onsubmit={(event) => {
			event.preventDefault();
			save();
		}}
	>
		<input class="field" aria-label="Title" maxlength="100" bind:value={title} />
		<textarea
			class="field py-2"
			aria-label="Description"
			placeholder="Description"
			rows="2"
			maxlength="500"
			bind:value={description}></textarea>
		<div class="flex items-center gap-2">
			<button class="btn-quiet">Save title</button>
			{#if saved}<span class="text-sm text-emerald-400" role="status">Saved</span>{/if}
		</div>
		<p class="text-xs text-slate-400">Also shown on public links and in Discord.</p>
	</form>
</section>

<section class="space-y-2" aria-label="Collections">
	<h3 class="text-xs font-semibold text-slate-400 uppercase">Collections</h3>
	{#each collections as collection (collection.id)}
		<label class="flex min-h-8 items-center gap-2 text-sm">
			<input
				type="checkbox"
				class="size-4 accent-accent"
				checked={detail.collections.includes(collection.id)}
				onchange={(event) => {
					const member = event.currentTarget.checked;
					attempt(() => put(collection.id, member));
				}}
			/>
			{collection.name}
		</label>
	{/each}
	<form
		class="flex gap-2"
		onsubmit={(event) => {
			event.preventDefault();
			create();
		}}
	>
		<input
			class="field min-w-0 flex-1"
			aria-label="New collection"
			placeholder="New collection"
			maxlength="100"
			required
			bind:value={name}
		/>
		<button class="btn-quiet">Add</button>
	</form>
</section>
{#if error}<p class="text-sm text-rose-400" role="alert">{error}</p>{/if}
