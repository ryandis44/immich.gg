<script lang="ts">
	import { untrack } from 'svelte';
	import { api, type Check, type Field } from './api';
	import { groupFields, initialValues, submission } from './settings';

	interface Props {
		fields: Field[];
		testPath: string;
		savePath: string;
		saveMethod: 'POST' | 'PUT';
		headers?: Record<string, string>;
		onsaved: () => void;
	}

	let { fields, testPath, savePath, saveMethod, headers = {}, onsaved }: Props = $props();

	let values = $state(untrack(() => initialValues(fields)));
	let checks = $state<Check[]>([]);
	let error = $state('');
	let busy = $state(false);

	async function send(path: string, method: string) {
		busy = true;
		error = '';
		checks = [];
		try {
			const result = await api<{ checks: Check[]; saved?: boolean }>(path, {
				method,
				headers,
				body: { values: submission(fields, values) }
			});
			checks = result.checks;
			if (result.saved) onsaved();
		} catch (e) {
			error = (e as Error).message;
		} finally {
			busy = false;
		}
	}
</script>

<form
	class="space-y-5"
	onsubmit={(event) => {
		event.preventDefault();
		send(savePath, saveMethod);
	}}
>
	{#each groupFields(fields) as [group, members] (group)}
		<fieldset class="panel">
			<legend class="sr-only">{group}</legend>
			<h2 class="mb-4 text-lg font-bold">{group}</h2>
			<div class="grid gap-4 sm:grid-cols-2">
				{#each members as field (field.key)}
					<label class="block">
						<span class="mb-1 flex flex-wrap items-baseline gap-2 text-sm font-medium">
							{field.label}
							{#if !field.required}<span class="text-xs text-slate-500">optional</span>{/if}
							{#if field.locked}
								<span class="rounded bg-line px-1.5 text-xs text-slate-300">
									set by environment
								</span>
							{/if}
						</span>
						{#if field.kind === 'bool'}
							<select
								class="field"
								name={field.key}
								disabled={field.locked}
								bind:value={values[field.key]}
							>
								<option value="FALSE">No</option>
								<option value="TRUE">Yes</option>
							</select>
						{:else}
							<input
								class="field"
								name={field.key}
								type={field.kind === 'secret' ? 'password' : field.kind === 'url' ? 'url' : 'text'}
								inputmode={field.kind === 'int' ? 'numeric' : undefined}
								autocomplete={field.kind === 'secret' ? 'new-password' : 'off'}
								autocapitalize="off"
								spellcheck="false"
								disabled={field.locked}
								placeholder={field.kind === 'secret' && field.is_set ? 'unchanged' : ''}
								bind:value={values[field.key]}
							/>
						{/if}
						{#if field.help}<span class="mt-1 block text-xs text-slate-400">{field.help}</span>{/if}
					</label>
				{/each}
			</div>
		</fieldset>
	{/each}

	{#if checks.length}
		<ul class="panel space-y-2" aria-label="Connection checks">
			{#each checks as check (check.name)}
				<li class="flex gap-3 text-sm">
					<span class={check.ok ? 'text-emerald-400' : 'text-rose-400'} aria-hidden="true">
						{check.ok ? '✓' : '✗'}
					</span>
					<span class="font-semibold">{check.name}</span>
					<span class="min-w-0 break-words text-slate-300">{check.detail}</span>
				</li>
			{/each}
		</ul>
	{/if}
	{#if error}<p class="text-sm text-rose-400" role="alert">{error}</p>{/if}

	<div class="flex flex-col gap-3 sm:flex-row sm:justify-end">
		<button type="button" class="btn-quiet" disabled={busy} onclick={() => send(testPath, 'POST')}>
			Test connections
		</button>
		<button type="submit" class="btn-primary" disabled={busy}>Save</button>
	</div>
</form>
