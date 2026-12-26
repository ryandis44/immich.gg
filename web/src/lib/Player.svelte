<script lang="ts">
	interface Props {
		/** The file as captured. */
		original: string;
		/** Immich's H.264 copy, for browsers that cannot show the original. */
		compatible: string;
		poster: string;
	}

	let { original, compatible, poster }: Props = $props();

	let fallback = $state(false);
	let failed = $state(false);
	let resumeAt = 0;
	let video = $state<HTMLVideoElement>();

	function use(wanted: boolean) {
		resumeAt = video?.currentTime ?? 0;
		failed = false;
		fallback = wanted;
	}

	// Whether this browser can play a file is only known by trying it.
	function unplayable() {
		if (fallback) failed = true;
		else use(true);
	}

	function loaded() {
		// No picture means only the audio was understood (e.g. HEVC without a decoder).
		if (video!.videoWidth === 0) unplayable();
		else if (resumeAt) video!.currentTime = resumeAt;
	}
</script>

<div class="flex size-full flex-col items-center justify-center gap-2">
	<!-- svelte-ignore a11y_media_has_caption (game captures have none) -->
	<video
		bind:this={video}
		class="min-h-0 w-full max-w-full flex-1 bg-black"
		src={fallback ? compatible : original}
		{poster}
		controls
		autoplay
		playsinline
		preload="metadata"
		onloadedmetadata={loaded}
		onerror={unplayable}
	></video>
	<div class="flex flex-wrap items-center justify-center gap-2 px-2 pb-2 text-xs">
		<div class="flex rounded-lg border border-line p-0.5" role="group" aria-label="Quality">
			{#each [['Original', false], ['Compatible', true]] as const as [label, value] (label)}
				<button
					class="min-h-8 cursor-pointer rounded-md px-3 font-semibold"
					class:bg-accent={fallback === value}
					aria-pressed={fallback === value}
					onclick={() => use(value)}
				>
					{label}
				</button>
			{/each}
		</div>
		{#if failed}
			<p class="text-rose-400" role="alert">This browser cannot play this clip.</p>
		{:else if fallback}
			<p class="text-slate-400" data-testid="compatible-note">Playing the compatible copy</p>
		{/if}
	</div>
</div>
