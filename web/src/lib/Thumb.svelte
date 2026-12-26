<script lang="ts">
	import { thumbHashToDataURL } from 'thumbhash';

	let { src, hash = null }: { src: string; hash?: string | null } = $props();

	// The blurred placeholder travels with the listing, so tiles are never blank.
	function placeholder(value: string | null) {
		if (!value) return '';
		try {
			return thumbHashToDataURL(Uint8Array.from(atob(value), (c) => c.charCodeAt(0)));
		} catch {
			return '';
		}
	}
	const blur = $derived(placeholder(hash));
</script>

<span
	class="block size-full bg-line bg-cover bg-center"
	style:background-image={blur ? `url(${blur})` : undefined}
>
	<img
		class="size-full object-cover"
		{src}
		alt=""
		loading="lazy"
		decoding="async"
		referrerpolicy="no-referrer"
	/>
</span>
