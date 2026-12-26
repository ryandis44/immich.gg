<script lang="ts">
	let { url }: { url: string } = $props();

	let input: HTMLInputElement;
	let copied = $state(false);

	async function copy() {
		input.select();
		// The clipboard API exists only on HTTPS and localhost.
		if (navigator.clipboard) await navigator.clipboard.writeText(url);
		else document.execCommand('copy');
		copied = true;
		setTimeout(() => (copied = false), 2000);
	}
</script>

<div class="flex gap-2">
	<input
		class="field min-w-0 flex-1"
		readonly
		aria-label="Share link"
		value={url}
		bind:this={input}
	/>
	<button class="btn-quiet" onclick={copy}>{copied ? 'Copied' : 'Copy'}</button>
</div>
