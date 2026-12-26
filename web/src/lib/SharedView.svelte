<script lang="ts">
	import { bytes, dateTime } from './format';
	import Player from './Player.svelte';
	import type { SharedItem } from './types';

	/** `base` is where the item's media lives. */
	let { item, base }: { item: SharedItem; base: string } = $props();
</script>

<figure class="space-y-3">
	<div class="flex h-[65dvh] items-center justify-center overflow-hidden rounded-2xl bg-black">
		{#if item.kind === 'video'}
			<Player
				original={`${base}/original`}
				compatible={`${base}/video.mp4`}
				poster={`${base}/image.jpg`}
			/>
		{:else}
			<img
				class="max-h-full max-w-full object-contain"
				src={`${base}/image.jpg`}
				alt={item.title}
			/>
		{/if}
	</div>
	<figcaption class="flex flex-col gap-3 sm:flex-row sm:items-center">
		<div class="mr-auto">
			<h2 class="text-xl font-black">{item.title}</h2>
			{#if item.description}
				<p class="whitespace-pre-line text-slate-300">{item.description}</p>
			{/if}
			<p class="text-sm text-slate-400">
				{dateTime(item.taken_at)}
				{#if item.width && item.height}· {item.width} × {item.height}{/if}
				{#if item.size_bytes}· {bytes(item.size_bytes)}{/if}
			</p>
		</div>
		<a class="btn-primary" href={`${base}/original?download=true`} download>Download original</a>
	</figcaption>
</figure>
