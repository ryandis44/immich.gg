<script lang="ts">
	import { goto } from '$app/navigation';
	import { api, type Field } from '#lib/api.js';
	import SettingsForm from '#lib/SettingsForm.svelte';
	import { loadSession, session } from '#lib/session.svelte.js';

	let token = $state('');
	let fields = $state<Field[] | null>(null);
	let error = $state('');

	const headers = $derived({ 'x-setup-token': token.trim() });

	async function unlock(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		try {
			fields = (await api<{ fields: Field[] }>('/api/setup/fields', { headers })).fields;
		} catch (e) {
			error = (e as Error).message;
		}
	}

	async function finished() {
		await loadSession();
		await goto('/', { replace: true });
	}
</script>

{#if !session.setupRequired}
	<div class="panel">
		<p class="mb-4">This instance is already set up.</p>
		<a class="btn-primary" href="/">Go home</a>
	</div>
{:else if !fields}
	<form class="panel mx-auto max-w-md" onsubmit={unlock}>
		<h1 class="text-2xl font-black">First-run setup</h1>
		<p class="mt-2 mb-5 text-sm text-slate-400">
			Enter the setup token from the server logs (or your <code>SETUP_TOKEN</code> value).
		</p>
		<label class="block">
			<span class="mb-1 block text-sm font-medium">Setup token</span>
			<input class="field" type="password" autocomplete="off" required bind:value={token} />
		</label>
		{#if error}<p class="mt-3 text-sm text-rose-400" role="alert">{error}</p>{/if}
		<button class="btn-primary mt-5 w-full" type="submit">Continue</button>
	</form>
{:else}
	<h1 class="mb-6 text-2xl font-black">Connect your services</h1>
	<SettingsForm
		{fields}
		{headers}
		testPath="/api/setup/test"
		savePath="/api/setup"
		saveMethod="POST"
		onsaved={finished}
	/>
{/if}
