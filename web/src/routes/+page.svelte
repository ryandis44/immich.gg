<script lang="ts">
	import { api } from '#lib/api.js';
	import Library from '#lib/Library.svelte';
	import { session } from '#lib/session.svelte.js';
	import type { Account, Facets } from '#lib/types.js';

	let account = $state<Account | null>(null);
	let facets = $state<Facets | null>(null);
	let loaded = $state(false);
	let error = $state('');

	const syncing = $derived(!!account && (account.sync.running || account.sync.pending));

	async function load() {
		error = '';
		try {
			account = (await api<{ account: Account | null }>('/api/immich/account')).account;
			facets = account ? await api<Facets>('/api/library/facets') : null;
		} catch (e) {
			error = (e as Error).message;
		}
		loaded = true;
	}

	$effect(() => {
		if (session.user) load();
	});

	// While the first sync runs, look again until there is something to show.
	$effect(() => {
		if (!syncing || (facets && facets.images + facets.videos > 0)) return;
		const poll = setInterval(load, 1500);
		return () => clearInterval(poll);
	});
</script>

{#if !session.user}
	{#if !session.setupRequired}
		<section class="mx-auto max-w-md py-10 text-center">
			<h1 class="text-4xl font-black tracking-tight">Your clips, at full quality.</h1>
			<p class="mt-3 text-slate-400">Organize, browse and share the games you have captured.</p>
			<a class="btn-primary mt-8 w-full" href="/api/auth/login" data-sveltekit-reload>Sign in</a>
		</section>
	{/if}
{:else if error}
	<div class="panel">
		<p class="mb-3 text-rose-400" role="alert">{error}</p>
		<button class="btn-primary" onclick={load}>Try again</button>
	</div>
{:else if !loaded}
	<p class="text-slate-400">Loading…</p>
{:else if facets && facets.images + facets.videos > 0}
	<Library {facets} onchange={load} />
{:else}
	<section class="panel">
		<h1 class="text-2xl font-black">
			Welcome, {session.user.display_name ?? session.user.username}
		</h1>
		<p class="mt-2 mb-5 text-slate-300">
			You are signed in as <strong data-testid="role">{session.user.role}</strong>.
			{#if syncing}
				Your library is syncing…
			{:else if account}
				Choose which albums hold your clips and screenshots.
			{:else}
				Link your Immich API key to see your library.
			{/if}
		</p>
		<a class="btn-primary" href="/account">{account ? 'Choose albums' : 'Link Immich'}</a>
	</section>
{/if}
