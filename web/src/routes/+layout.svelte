<script lang="ts">
	import '../app.css';
	import { onMount, type Snippet } from 'svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { loadSession, session, signOut } from '#lib/session.svelte.js';

	let { children }: { children: Snippet } = $props();

	// A public share page needs no session, and shows nothing of the app around it.
	const shared = $derived(page.url.pathname.startsWith('/s/'));

	onMount(() => {
		if (!shared) loadSession();
	});

	const links = $derived([
		['/', 'Library'],
		['/games', 'Games'],
		['/collections', 'Collections'],
		['/shares', 'Shared'],
		['/account', 'Account'],
		...(session.user?.role === 'admin' ? [['/settings', 'Settings']] : [])
	]);

	$effect(() => {
		if (session.ready && session.setupRequired && page.url.pathname !== '/setup') {
			goto('/setup', { replace: true });
		}
	});
</script>

<svelte:head>
	{#if !shared}<title>immich.gg</title>{/if}
</svelte:head>

{#if shared}
	<main class="mx-auto max-w-5xl px-4 py-4">
		<p class="mb-3 text-lg font-black tracking-tight">immich<span class="text-accent">.gg</span></p>
		{@render children()}
	</main>
{:else}
	<header class="border-b border-line">
		<nav class="mx-auto flex min-h-16 max-w-7xl flex-wrap items-center gap-x-3 px-4">
			<a href="/" class="mr-auto text-lg font-black tracking-tight sm:mr-4">
				immich<span class="text-accent">.gg</span>
			</a>
			{#if session.user}
				<div
					class="order-last flex w-full gap-1 overflow-x-auto sm:order-none sm:mr-auto sm:w-auto"
				>
					{#each links as [href, label] (href)}
						<a
							{href}
							class="px-3 py-3 text-sm font-semibold text-slate-400 hover:text-white aria-[current=page]:text-white"
							aria-current={page.url.pathname === href ? 'page' : undefined}
						>
							{label}
						</a>
					{/each}
				</div>
				<span class="hidden text-sm text-slate-400 sm:inline">
					{session.user.display_name ?? session.user.username}
				</span>
				<button class="btn-quiet my-2" onclick={signOut}>Sign out</button>
			{/if}
		</nav>
	</header>

	<main class="mx-auto max-w-7xl px-4 py-4 sm:py-8">
		{#if !session.ready}
			<p class="text-slate-400">Loading…</p>
		{:else if session.error}
			<div class="panel">
				<p class="mb-4 text-rose-400" role="alert">{session.error}</p>
				<button class="btn-primary" onclick={loadSession}>Try again</button>
			</div>
		{:else}
			{@render children()}
		{/if}
	</main>
{/if}
