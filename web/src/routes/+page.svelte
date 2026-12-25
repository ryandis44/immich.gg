<script lang="ts">
	import { session } from '#lib/session.svelte.js';
</script>

{#if session.user}
	<section class="panel">
		<h1 class="text-2xl font-black">
			Welcome, {session.user.display_name ?? session.user.username}
		</h1>
		<p class="mt-2 text-slate-300">
			You are signed in as <strong data-testid="role">{session.user.role}</strong>. Your library
			arrives with the next phase: linking your Immich API key.
		</p>
	</section>
{:else if !session.setupRequired}
	<section class="mx-auto max-w-md py-10 text-center">
		<h1 class="text-4xl font-black tracking-tight">Your clips, at full quality.</h1>
		<p class="mt-3 text-slate-400">Organize, browse and share the games you have captured.</p>
		<a class="btn-primary mt-8 w-full" href="/api/auth/login" data-sveltekit-reload>Sign in</a>
	</section>
{/if}
