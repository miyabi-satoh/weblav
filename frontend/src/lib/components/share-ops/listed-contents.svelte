<script lang="ts">
	import type { components } from '#lib/api/schema.js';

	/** 操作すると開けなくなるホームのコンテンツの一覧。削除と、上書きの確認に出す。 */
	let { note, listed }: { note: string; listed: components['schemas']['ListedAs'][] } = $props();
</script>

<div class="flex flex-col gap-2 text-sm">
	<p>{note}</p>
	<ul class="list-disc pl-5">
		{#each listed as content (content.contentId)}
			<li class="wrap-anywhere">{content.title}</li>
		{/each}
	</ul>
</div>
