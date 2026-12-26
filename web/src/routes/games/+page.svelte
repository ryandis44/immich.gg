<script lang="ts">
	import { api } from '#lib/api.js';
	import { session } from '#lib/session.svelte.js';
	import Thumb from '#lib/Thumb.svelte';
	import { thumbnailUrl, type Facets } from '#lib/types.js';

	let facets = $state<Facets | null>(null);
	let error = $state('');

	$effect(() => {
		if (session.user) {
			api<Facets>('/api/library/facets')
				.then((result) => (facets = result))
				.catch((e: Error) => (error = e.message));
		}
	});
</script>

<h1 class="mb-4 text-2xl font-black">Games</h1>
{#if !session.user}
	<a class="btn-primary" href="/api/auth/login?return_to=/games" data-sveltekit-reload>Sign in</a>
{:else if error}
	<p class="text-rose-400" role="alert">{error}</p>
{:else if !facets}
	<p class="text-slate-400">Loading…</p>
{:else}
	<ul class="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5">
		{#each facets.games as game (game.name)}
			<li>
				<a
					class="block overflow-hidden rounded-xl border border-line bg-panel hover:border-accent"
					href={`/?${new URLSearchParams({ game: game.name })}`}
				>
					<span class="block aspect-video">
						<Thumb src={thumbnailUrl(game.cover_id, game.cover_version)} />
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
{/if}
