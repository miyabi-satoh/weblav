<script lang="ts">
	import type { Snippet } from 'svelte';
	import FileIcon from '@lucide/svelte/icons/file';
	import {
		browseRowClass,
		browseRowPressClass,
		browseRowTextClass,
		type RowThumbnail
	} from '#lib/list-row.ts';
	import ListRowNewTab from '#lib/components/list-row-new-tab.svelte';
	import ListRowIcon from '#lib/components/list-row-icon.svelte';
	import * as m from '#lib/paraglide/messages.js';

	// 閲覧側の一覧の、ページ内では開かず新しいタブで開くファイルと HTML ページの行・タイル (→ #lib/list-row.ts)。
	let {
		href,
		icon = FileIcon,
		thumbnail,
		compact = false,
		children,
		subtitle,
		trailing
	}: {
		/** サーバーへの直リンク (→ #lib/api/urls.ts)。 */
		href: string;
		icon?: typeof FileIcon;
		/** 縮小画像を出すなら、その URL (→ docs/ui.md「画像のプレビュー」)。 */
		thumbnail?: RowThumbnail;
		/** フォルダー一覧の詰めた行 (`browseRowClass(true)`) にする。タイルには効かない。 */
		compact?: boolean;
		/** 行のタイトル。これを包むリンクの押せる範囲が、行いっぱいに広がる。 */
		children: Snippet;
		/** タイトルの下に置く2段目。 */
		subtitle?: Snippet;
		/** 行の右端に置くもの (「作成者のみ」の印・⋮ のメニュー)。 */
		trailing?: Snippet;
	} = $props();
</script>

<div class={browseRowClass(compact)}>
	<ListRowIcon {icon} {compact} {thumbnail} />
	<span class={browseRowTextClass()}>
		<a {href} class={browseRowPressClass()} target="_blank" rel="external noopener noreferrer">
			<ListRowNewTab>{@render children()}</ListRowNewTab>
			<span class="sr-only">{m.contents_opens_in_new_tab()}</span>
		</a>
		{@render subtitle?.()}
	</span>
	{@render trailing?.()}
</div>
