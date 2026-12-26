<script lang="ts">
	import { page } from '$app/state';
	import { signOut } from '#lib/session.svelte.js';

	const messages: Record<string, string> = {
		no_role: 'Your account has not been given access to immich.gg. Ask an administrator.',
		expired: 'That sign-in attempt expired. Please try again.',
		unavailable: 'The sign-in service cannot be reached right now.'
	};

	const reason = $derived(page.url.searchParams.get('reason') ?? '');
</script>

<div class="panel mx-auto max-w-md">
	<h1 class="text-2xl font-black">Could not sign in</h1>
	<p class="mt-2 mb-6 text-slate-300">{messages[reason] ?? 'Signing in failed.'}</p>
	<div class="flex flex-col gap-3 sm:flex-row">
		{#if reason === 'no_role'}
			<button class="btn-primary" onclick={signOut}>Use a different account</button>
		{:else}
			<a class="btn-primary" href="/api/auth/login" data-sveltekit-reload>Try again</a>
		{/if}
		<a class="btn-quiet" href="/">Home</a>
	</div>
</div>
