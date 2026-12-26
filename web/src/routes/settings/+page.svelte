<script lang="ts">
	import { api, type Field } from '#lib/api.js';
	import SettingsForm from '#lib/SettingsForm.svelte';
	import { session } from '#lib/session.svelte.js';

	let fields = $state<Field[] | null>(null);
	let version = $state(0);
	let saved = $state(false);
	let error = $state('');

	const isAdmin = $derived(session.user?.role === 'admin');

	async function load() {
		try {
			fields = (await api<{ fields: Field[] }>('/api/admin/settings')).fields;
			// Remounts the form so that it starts from the stored values.
			version += 1;
		} catch (e) {
			error = (e as Error).message;
		}
	}

	$effect(() => {
		if (isAdmin) load();
	});
</script>

{#if !isAdmin}
	<div class="panel"><p>Only administrators can change settings.</p></div>
{:else}
	<h1 class="mb-6 text-2xl font-black">Settings</h1>
	{#if saved}<p class="mb-4 text-sm text-emerald-400" role="status">Settings saved.</p>{/if}
	{#if error}<p class="mb-4 text-sm text-rose-400" role="alert">{error}</p>{/if}
	{#if fields}
		{#key version}
			<SettingsForm
				{fields}
				testPath="/api/admin/settings/test"
				savePath="/api/admin/settings"
				saveMethod="PUT"
				onsaved={() => {
					saved = true;
					load();
				}}
			/>
		{/key}
	{/if}
{/if}
