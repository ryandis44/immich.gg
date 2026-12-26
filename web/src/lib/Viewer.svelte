<script lang="ts">
	import { api } from './api';
	import { bytes, dateTime, duration } from './format';
	import type { Filters } from './query';
	import { thumbnailUrl, type Detail } from './types';

	interface Props {
		id: string;
		hasPrevious: boolean;
		hasNext: boolean;
		onstep: (by: number) => void;
		onclose: () => void;
		onfilter: (update: Partial<Filters>) => void;
	}

	let { id, hasPrevious, hasNext, onstep, onclose, onfilter }: Props = $props();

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
	}

	function keys(event: KeyboardEvent) {
		if (event.key === 'ArrowLeft' && hasPrevious) onstep(-1);
		if (event.key === 'ArrowRight' && hasNext) onstep(1);
	}
</script>

<svelte:window onkeydown={keys} />

<dialog
	class="m-0 h-dvh max-h-none w-screen max-w-none bg-ink p-0 text-slate-100"
	aria-label="Viewer"
	{@attach modal}
	oncancel={(event) => {
		event.preventDefault();
		onclose();
	}}
>
	<div class="flex h-full flex-col overflow-y-auto lg:flex-row lg:overflow-hidden">
		<div class="relative flex min-h-[45dvh] flex-1 items-center justify-center bg-black">
			{#if detail}
				<img
					class="max-h-[70dvh] max-w-full object-contain lg:max-h-dvh"
					src={thumbnailUrl(detail.id, detail.version, 'preview')}
					alt={detail.file_name}
				/>
				{#if detail.kind === 'video'}
					<p class="absolute bottom-3 rounded-lg bg-black/80 px-3 py-1 text-sm">
						▶ {duration(detail.duration_ms ?? 0)} · playback arrives in the next phase
					</p>
				{/if}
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
				<p class="text-lg font-bold">{dateTime(detail.taken_at)}</p>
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
			{/if}
		</aside>
	</div>
</dialog>
