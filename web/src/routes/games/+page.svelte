<script lang="ts">
	import { api } from '#lib/api.js';
	import { session } from '#lib/session.svelte.js';
	import Thumb from '#lib/Thumb.svelte';
	import { thumbnailUrl, type ArtSource, type Facets } from '#lib/types.js';

	const names = { steamgriddb: 'SteamGridDB', igdb: 'IGDB', clips: 'My clips' };
	const STORED = 'igg-game-art';

	let facets = $state<Facets | null>(null);
	let error = $state('');
	let wanted = $state(localStorage.getItem(STORED) ?? '');

	const sources = $derived(facets?.art_sources ?? []);
	const choices = $derived<(ArtSource | 'clips')[]>([...sources, 'clips']);
	const chosen = $derived(choices.find((choice) => choice === wanted) ?? choices[0]);

	/** The chosen source's cover, else the other's; a clip's picture is the last resort. */
	function cover(game: Facets['games'][number]) {
		return chosen === 'clips' ? null : (game[chosen] ?? game.steamgriddb ?? game.igdb);
	}

	function choose(choice: ArtSource | 'clips') {
		wanted = choice;
		localStorage.setItem(STORED, choice);
	}

	$effect(() => {
		if (session.user) {
			api<Facets>('/api/library/facets')
				.then((result) => (facets = result))
				.catch((e: Error) => (error = e.message));
		}
	});
</script>

<div class="mb-4 flex flex-wrap items-center justify-between gap-2">
	<h1 class="text-2xl font-black">Games</h1>
	{#if sources.length}
		<div class="flex rounded-xl border border-line p-1" role="group" aria-label="Pictures">
			{#each choices as choice (choice)}
				<button
					class="min-h-9 cursor-pointer rounded-lg px-3 text-sm font-semibold"
					class:bg-accent={chosen === choice}
					aria-pressed={chosen === choice}
					onclick={() => choose(choice)}
				>
					{names[choice]}
				</button>
			{/each}
		</div>
	{/if}
</div>
{#if !session.user}
	<a class="btn-primary" href="/api/auth/login?return_to=/games" data-sveltekit-reload>Sign in</a>
{:else if error}
	<p class="text-rose-400" role="alert">{error}</p>
{:else if !facets}
	<p class="text-slate-400">Loading…</p>
{:else}
	<ul
		class={[
			'grid grid-cols-2 gap-3 sm:grid-cols-3',
			chosen === 'clips' ? 'lg:grid-cols-4 xl:grid-cols-5' : 'lg:grid-cols-5 xl:grid-cols-6'
		]}
	>
		{#each facets.games as game (game.name)}
			{@const art = cover(game)}
			<li>
				<a
					class="block overflow-hidden rounded-xl border border-line bg-panel hover:border-accent"
					href={`/?${new URLSearchParams({ game: game.name })}`}
				>
					<span class={['block', chosen === 'clips' ? 'aspect-video' : 'aspect-2/3']}>
						{#key art}
							<Thumb src={art ?? thumbnailUrl(game.cover_id, game.cover_version)} />
						{/key}
					</span>
					<span class="block p-3">
						<span class="block truncate font-bold">{game.name}</span>
						<span class="text-xs text-slate-400">
							{game.videos} clips · {game.count - game.videos} screenshots
						</span>
					</span>
				</a>
			</li>
		{:else}
			<li class="panel col-span-full text-slate-300">
				No games yet. Tag items in Immich as <code>Video Games/Name</code>, then sync.
			</li>
		{/each}
	</ul>
	{#if chosen !== 'clips'}
		<p class="mt-4 text-xs text-slate-500">Cover art from {names[chosen]}.</p>
	{/if}
{/if}
