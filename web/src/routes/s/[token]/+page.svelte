<script lang="ts">
	import { page } from '$app/state';
	import { api } from '#lib/api.js';
	import { bytes, dateTime } from '#lib/format.js';
	import Player from '#lib/Player.svelte';
	import type { SharedItem } from '#lib/types.js';

	const token = $derived(page.params.token);
	const base = $derived(`/s/${token}`);

	let item = $state<SharedItem | null>(null);
	let error = $state('');

	$effect(() => {
		api<SharedItem>(`/api/share/${token}`)
			.then((result) => (item = result))
			.catch((e: Error) => (error = e.message));
	});
</script>

<svelte:head>
	<meta name="robots" content="noindex" />
	{#if item}<title>{item.title}</title>{/if}
</svelte:head>

{#if error}
	<div class="panel mx-auto mt-10 max-w-md text-center">
		<p role="alert">{error}</p>
	</div>
{:else if item}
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
				<h1 class="text-xl font-black">{item.title}</h1>
				<p class="text-sm text-slate-400">
					{dateTime(item.taken_at)}
					{#if item.width && item.height}· {item.width} × {item.height}{/if}
					{#if item.size_bytes}· {bytes(item.size_bytes)}{/if}
				</p>
			</div>
			<a class="btn-primary" href={`${base}/original?download=true`} download>Download original</a>
		</figcaption>
	</figure>
{:else}
	<p class="text-slate-400">Loading…</p>
{/if}
