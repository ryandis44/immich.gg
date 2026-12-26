<script lang="ts">
	import type { Permission } from './types';

	let { permissions }: { permissions: Permission[] } = $props();
</script>

<ul class="space-y-2" aria-label="Permissions">
	{#each permissions as permission (permission.name)}
		<li class="flex items-baseline gap-3 text-sm" data-granted={permission.granted}>
			<span class={permission.granted ? 'text-emerald-400' : 'text-rose-400'} aria-hidden="true">
				{permission.granted ? '✓' : '✗'}
			</span>
			<code class="w-32 shrink-0">{permission.name}</code>
			<span class="text-slate-300">
				{permission.purpose}{permission.required ? '' : ' (optional)'}
				<span class="sr-only">{permission.granted ? 'granted' : 'missing'}</span>
			</span>
		</li>
	{/each}
</ul>
