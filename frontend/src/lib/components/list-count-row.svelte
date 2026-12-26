<script lang="ts">
	import type { Snippet } from 'svelte';
	import { formatNumber } from '#lib/format.ts';
	import { browseGutterClass } from '#lib/list-row.ts';
	import { listCountRowClass } from '#lib/page-layout.ts';
	import * as m from '#lib/paraglide/messages.js';

	// 閲覧の一覧の件数の行 (→ docs/ui.md「UI 全般」)。アーカイブの件数と同じ所・同じ形にする。
	let {
		shown,
		total,
		children
	}: {
		/** 名前で絞り込んでいる間の、残った数。絞り込んでいなければ省く。 */
		shown?: number;
		total: number;
		/** 行の右端に置くもの (「選択」)。 */
		children?: Snippet;
	} = $props();
</script>

<div class={[listCountRowClass, browseGutterClass]}>
	<p class="text-muted-foreground">
		{shown === undefined
			? m.common_item_count({ count: formatNumber(total) })
			: m.browse_list_count_filtered({ shown: formatNumber(shown), count: formatNumber(total) })}
	</p>
	{@render children?.()}
</div>
