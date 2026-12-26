<script lang="ts">
	import { api } from './api';
	import Curate from './Curate.svelte';
	import { bytes, dateTime } from './format';
	import Player from './Player.svelte';
	import type { Filters } from './query';
	import SharePanel from './SharePanel.svelte';
	import { thumbnailUrl, type Detail } from './types';

	interface Props {
		id: string;
		hasPrevious: boolean;
		hasNext: boolean;
		onstep: (by: number) => void;
		onclose: () => void;
		onfilter: (update: Partial<Filters>) => void;
		onchange: (id: string, title: string | null) => void;
	}

	let { id, hasPrevious, hasNext, onstep, onclose, onfilter, onchange }: Props = $props();

	let detail = $state<Detail | null>(null);
	let error = $state('');

	$effect(() => {
		const wanted = id;
		detail = null;
		error = '';
		api<Detail>(`/api/library/assets/${wanted}`)
			.then((result) => wanted === id && (detail = result))
			.catch((e: Error) => wanted === id && (error = e.message));
	});

	// Closing goes back in history first, so the filter is applied after that lands.
	function filterBy(update: Partial<Filters>) {
		addEventListener('popstate', () => setTimeout(() => onfilter(update)), { once: true });
		onclose();
	}

	/** `showModal` traps focus and closes on Escape. */
	function modal(node: HTMLDialogElement) {
		node.showModal();
		// Focus the dialog, not the player, so arrows step through items until the player is used.
		node.focus();
	}

	function keys(event: KeyboardEvent) {
		// Arrows seek in the player and move within fields.
		if ((event.target as HTMLElement).closest('video, input, select, textarea')) return;
		if (event.key === 'ArrowLeft' && hasPrevious) onstep(-1);
		if (event.key === 'ArrowRight' && hasNext) onstep(1);
	}
</script>

<svelte:window onkeydown={keys} />

<dialog
	class="m-0 h-dvh max-h-none w-screen max-w-none bg-ink p-0 text-slate-100"
	aria-label="Viewer"
	tabindex="-1"
	{@attach modal}
	oncancel={(event) => {
		event.preventDefault();
		onclose();
	}}
>
	<div class="flex h-full flex-col overflow-y-auto lg:flex-row lg:overflow-hidden">
		<div
			class="relative flex h-[55dvh] shrink-0 items-center justify-center bg-black lg:h-auto lg:flex-1"
		>
			{#if detail?.kind === 'video'}
				{#key detail.id}
					<Player
						original={`/api/library/assets/${detail.id}/original`}
						compatible={`/api/library/assets/${detail.id}/video`}
						poster={thumbnailUrl(detail.id, detail.version, 'preview')}
					/>
				{/key}
			{:else if detail}
				<img
					class="max-h-full max-w-full object-contain"
					src={thumbnailUrl(detail.id, detail.version, 'preview')}
					alt={detail.file_name}
				/>
			{:else if error}
				<p class="text-rose-400" role="alert">{error}</p>
			{:else}
				<p class="text-slate-400">Loading…</p>
			{/if}
		</div>

		<aside class="flex flex-col gap-4 p-4 lg:w-80 lg:overflow-y-auto">
			<div class="flex gap-2">
				<button class="btn-quiet flex-1" disabled={!hasPrevious} onclick={() => onstep(-1)}>
					Previous
				</button>
				<button class="btn-quiet flex-1" disabled={!hasNext} onclick={() => onstep(1)}>Next</button>
				<button class="btn-primary flex-1" onclick={onclose}>Close</button>
			</div>
			{#if detail}
				<div>
					{#if detail.title}<h2 class="text-xl font-black">{detail.title}</h2>{/if}
					<p class="text-lg font-bold">{dateTime(detail.taken_at)}</p>
					{#if detail.description}
						<p class="text-sm whitespace-pre-line text-slate-300">{detail.description}</p>
					{/if}
				</div>
				<div>
					<h3 class="mb-1 text-xs font-semibold text-slate-400 uppercase">Game</h3>
					<div class="flex flex-wrap gap-2">
						{#each detail.games as game (game)}
							<button class="btn-quiet" onclick={() => filterBy({ game, untagged: false })}>
								{game}
							</button>
						{:else}
							<p class="text-sm text-slate-400">Not tagged</p>
						{/each}
					</div>
				</div>
				{#if detail.people.length}
					<div>
						<h3 class="mb-1 text-xs font-semibold text-slate-400 uppercase">People</h3>
						<div class="flex flex-wrap gap-2">
							{#each detail.people as person (person.id)}
								<button
									class="btn-quiet gap-2 pl-2"
									onclick={() => filterBy({ person: person.id })}
								>
									<img
										class="size-7 rounded-full bg-line object-cover"
										src={`/api/library/people/${person.id}/thumbnail`}
										alt=""
									/>
									{person.name}
								</button>
							{/each}
						</div>
					</div>
				{/if}
				<dl class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-sm">
					{#if detail.width && detail.height}
						<dt class="text-slate-400">Resolution</dt>
						<dd>{detail.width} × {detail.height}</dd>
					{/if}
					{#if detail.size_bytes}
						<dt class="text-slate-400">Size</dt>
						<dd>{bytes(detail.size_bytes)}</dd>
					{/if}
					<dt class="text-slate-400">File</dt>
					<dd class="break-all">{detail.file_name}</dd>
				</dl>
				<a
					class="btn-quiet"
					href={`/api/library/assets/${detail.id}/original?download=true`}
					download
				>
					Download original
				</a>
				{#key detail.id}
					<Curate
						{detail}
						onchange={(update) => {
							if (!detail) return;
							detail = { ...detail, ...update };
							onchange(detail.id, detail.title);
						}}
					/>
				{/key}
				<SharePanel target={{ asset_id: detail.id }} />
			{/if}
		</aside>
	</div>
</dialog>
