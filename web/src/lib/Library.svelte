<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api } from './api';
	import { duration, monthLabel } from './format';
	import { readFilters, writeFilters, type Filters } from './query';
	import Thumb from './Thumb.svelte';
	import { thumbnailUrl, type Facets, type Item } from './types';
	import Viewer from './Viewer.svelte';

	let { facets, onchange }: { facets: Facets; onchange: () => void } = $props();

	const filters = $derived(readFilters(page.url.searchParams));
	const query = $derived(writeFilters(filters).toString());

	let items = $state<Item[]>([]);
	let cursor = $state<string | null>(null);
	let loading = $state(false);
	let error = $state('');
	// Bumped on every new filter, so that late answers to an old one are dropped.
	let generation = 0;

	async function load(reset: boolean) {
		if (reset) {
			generation += 1;
			items = [];
			cursor = null;
		} else if (loading || !cursor) {
			return;
		}
		const mine = generation;
		const params = new URLSearchParams(query);
		if (cursor && !reset) params.set('cursor', cursor);
		loading = true;
		error = '';
		try {
			const result = await api<{ items: Item[]; next_cursor: string | null }>(
				`/api/library/assets?${params}`
			);
			if (mine !== generation) return;
			items = reset ? result.items : [...items, ...result.items];
			cursor = result.next_cursor;
		} catch (e) {
			if (mine === generation) error = (e as Error).message;
		}
		if (mine === generation) loading = false;
	}

	$effect(() => {
		// Reload when the filters change, and only then.
		void query;
		queueMicrotask(() => load(true));
	});

	const months = $derived([...Map.groupBy(items, (item) => monthLabel(item.taken_at))]);

	/** Loads the next page as the end of the grid comes near. */
	function nearEnd(node: HTMLElement) {
		const observer = new IntersectionObserver(
			(entries) => entries.some((e) => e.isIntersecting) && load(false),
			{ rootMargin: '800px' }
		);
		observer.observe(node);
		return () => observer.disconnect();
	}

	function change(update: Partial<Filters>) {
		const params = writeFilters({ ...filters, ...update }).toString();
		goto(params ? `/?${params}` : '/', { replace: true, reset: false });
	}

	const open = (id: string, replace = false) =>
		goto(page.url.pathname + page.url.search, { shallow: true, replace, state: { item: id } });

	const openIndex = $derived(items.findIndex((item) => item.id === page.state.item));

	function step(by: number) {
		const next = items[openIndex + by];
		if (next) open(next.id, true);
		if (openIndex + by >= items.length - 5) load(false);
	}

	/** Something was renamed or collected in the viewer. */
	function changed(id: string, title: string | null) {
		items = items.map((item) => (item.id === id ? { ...item, title } : item));
		onchange();
	}

	const types = [
		['', 'All'],
		['video', 'Clips'],
		['image', 'Screenshots']
	] as const;
</script>

<div class="mb-4 grid grid-cols-2 gap-2 sm:flex sm:flex-wrap" role="search">
	<div class="col-span-2 flex rounded-xl border border-line p-1" role="group" aria-label="Type">
		{#each types as [value, label] (value)}
			<button
				class="min-h-9 flex-1 cursor-pointer rounded-lg px-3 text-sm font-semibold sm:flex-none"
				class:bg-accent={filters.type === value}
				aria-pressed={filters.type === value}
				onclick={() => change({ type: value })}
			>
				{label}
			</button>
		{/each}
	</div>
	<select
		class="field sm:w-52"
		aria-label="Game"
		value={filters.untagged ? ':untagged' : filters.game}
		onchange={(event) => {
			const value = event.currentTarget.value;
			const untagged = value === ':untagged';
			change({ untagged, game: untagged ? '' : value });
		}}
	>
		<option value="">All games</option>
		{#each facets.games as game (game.name)}
			<option value={game.name}>{game.name} ({game.count})</option>
		{/each}
		{#if facets.untagged}<option value=":untagged">No game ({facets.untagged})</option>{/if}
	</select>
	<select
		class="field sm:w-52"
		aria-label="Person"
		value={filters.person}
		onchange={(event) => change({ person: event.currentTarget.value })}
	>
		<option value="">Anyone</option>
		{#each facets.people as person (person.id)}
			<option value={person.id}>{person.name} ({person.count})</option>
		{/each}
	</select>
	{#if facets.collections.length}
		<select
			class="field sm:w-52"
			aria-label="Collection"
			value={filters.collection}
			onchange={(event) => change({ collection: event.currentTarget.value })}
		>
			<option value="">Any collection</option>
			{#each facets.collections as collection (collection.id)}
				<option value={collection.id}>{collection.name} ({collection.count})</option>
			{/each}
		</select>
	{/if}
	<select
		class="field sm:w-32"
		aria-label="Year"
		value={filters.year}
		onchange={(event) => change({ year: event.currentTarget.value })}
	>
		<option value="">Any year</option>
		{#each facets.years as year (year)}
			<option value={String(year)}>{year}</option>
		{/each}
	</select>
	<select
		class="field sm:w-40"
		aria-label="Order"
		value={filters.order}
		onchange={(event) => change({ order: event.currentTarget.value as Filters['order'] })}
	>
		<option value="desc">Newest first</option>
		<option value="asc">Oldest first</option>
	</select>
</div>

{#each months as [month, members] (month)}
	<section class="mb-6 [contain-intrinsic-size:auto_600px] [content-visibility:auto]">
		<h2 class="mb-2 text-sm font-bold text-slate-300">{month}</h2>
		<ul class="grid grid-cols-2 gap-2 sm:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5">
			{#each members as item (item.id)}
				<li>
					<button
						class="relative block aspect-video w-full cursor-pointer overflow-hidden rounded-xl border border-line hover:border-accent"
						data-testid="tile"
						aria-label={[item.kind === 'video' ? 'Clip' : 'Screenshot', item.title, ...item.games]
							.filter(Boolean)
							.join(', ')}
						onclick={() => open(item.id)}
					>
						<Thumb src={thumbnailUrl(item.id, item.version)} hash={item.thumbhash} />
						{#if item.kind === 'video'}
							<span
								class="absolute top-1.5 right-1.5 rounded-md bg-black/75 px-1.5 text-xs font-semibold"
							>
								▶ {duration(item.duration_ms ?? 0)}
							</span>
						{/if}
						{#if item.title || item.games.length}
							<span
								class="absolute inset-x-0 bottom-0 truncate bg-linear-to-t from-black/85 px-2 pt-4 pb-1 text-left text-xs font-semibold"
							>
								{item.title ?? item.games.join(' · ')}
							</span>
						{/if}
					</button>
				</li>
			{/each}
		</ul>
	</section>
{/each}

{#if error}
	<div class="panel">
		<p class="mb-3 text-rose-400" role="alert">{error}</p>
		<button class="btn-primary" onclick={() => load(items.length === 0)}>Try again</button>
	</div>
{:else if loading}
	<p class="py-6 text-center text-slate-400">Loading…</p>
{:else if !items.length}
	<p class="panel text-slate-300">Nothing matches these filters.</p>
{:else if cursor}
	{#key cursor}
		<div class="h-1" {@attach nearEnd}></div>
	{/key}
{/if}

{#if page.state.item}
	<Viewer
		id={page.state.item}
		hasPrevious={openIndex > 0}
		hasNext={openIndex >= 0 && openIndex < items.length - 1}
		onstep={step}
		onclose={() => history.back()}
		onfilter={(update) => change(update)}
		onchange={changed}
	/>
{/if}
