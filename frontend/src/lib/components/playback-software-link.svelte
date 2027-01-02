<script lang="ts">
	import { resolve } from '$app/paths';
	import * as m from '#lib/paraglide/messages.js';

	// 再生に要るソフトウェアが無いときに、マニュアルの入れ方を開く (→ #lib/media-support.ts)。
	let { class: className }: { class?: string } = $props();
</script>

<a
	href={resolve('/help/[slug]', { slug: 'troubleshooting' })}
	class={['underline underline-offset-4', className]}
	target="_blank"
	rel="noopener"
>
	{m.media_software_install_link()}
</a>
