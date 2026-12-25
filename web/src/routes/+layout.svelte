<script lang="ts">
	import '../app.css';
	import { onMount, type Snippet } from 'svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { loadSession, session, signOut } from '#lib/session.svelte.js';

	let { children }: { children: Snippet } = $props();

	onMount(loadSession);

	$effect(() => {
		if (session.ready && session.setupRequired && page.url.pathname !== '/setup') {
			goto('/setup', { replace: true });
		}
	});
</script>

<svelte:head><title>immich.gg</title></svelte:head>

<header class="border-b border-line">
	<nav class="mx-auto flex min-h-16 max-w-5xl items-center gap-3 px-4">
		<a href="/" class="mr-auto text-lg font-black tracking-tight">
			immich<span class="text-accent">.gg</span>
		</a>
		{#if session.user}
			{#if session.user.role === 'admin'}
				<a href="/settings" class="px-2 py-3 text-sm text-slate-300 hover:text-white">Settings</a>
			{/if}
			<span class="hidden text-sm text-slate-400 sm:inline">
				{session.user.display_name ?? session.user.username}
			</span>
			<button class="btn-quiet" onclick={signOut}>Sign out</button>
		{/if}
	</nav>
</header>

<main class="mx-auto max-w-5xl px-4 py-6 sm:py-10">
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
