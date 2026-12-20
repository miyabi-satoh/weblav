<script lang="ts">
	import RowActionsMenu from '#lib/components/row-actions-menu.svelte';
	import RowMark from '#lib/components/row-mark.svelte';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import { visibilityMark } from '#lib/row-marks.ts';
	import type { components } from '#lib/api/schema.js';
	import PencilIcon from '@lucide/svelte/icons/pencil';
	import * as m from '#lib/paraglide/messages.js';
	import { headerIconActionClass } from '#lib/header-action.ts';
	import { cn } from '#lib/utils.ts';
	import { pageHeadingTextClass } from '#lib/page-layout.ts';
	import type { Snippet } from 'svelte';

	// 閲覧の画面の見出し。書き換えられる人には、右端に編集ページへの入り口を出す (→ docs/ui.md「UI 全般」)。
	// 中に追加できる種類の画面では編集と追加を⋮のメニューにまとめ、ほかの画面ではペンを直に置く。

	type Props = {
		/** 見出しの文字。フォルダーの中やリンクの一覧のファイルでは、編集するコンテンツの名前と違う。 */
		heading: string;
		/** 「編集」の行き先 (コンテンツか共有の編集ページ)。 */
		editHref: string;
		/** 見え方が `public` より狭ければ、題の後ろにマークを出す (→ docs/ui.md「UI 全般」)。 */
		visibility?: components['schemas']['HeadingVisibility'];
		/** 編集するコンテンツの名前。「編集」の読み上げに使う。 */
		contentTitle: string;
		canEdit: boolean;
		/** ⋮のメニューの「編集」の後に並べる、この場所に追加する項目。渡すと、ペンの代わりに⋮を出す。 */
		addItems?: Snippet;
		/** この場所に追加できるか。できなければ `addItems` を出さない。 */
		canAdd?: boolean;
		/** 外側の段の余白。下に別の行を続ける画面が、既定の下の余白を外すのに使う。 */
		class?: string;
	};

	let {
		heading,
		editHref,
		contentTitle,
		canEdit,
		addItems,
		canAdd = false,
		visibility,
		class: className = 'mb-4'
	}: Props = $props();
	let mark = $derived(
		visibility && visibilityMark(visibility.effective, 'public', visibility.othersPrivate)
	);
</script>

<!-- 高さの違う見出しとボタンの中心を揃える。 -->
<div class={cn('flex items-center gap-2', className)}>
	<!-- マークは題のすぐ後ろに置き、ボタンは右端に寄せる。 -->
	<div class="flex min-w-0 flex-1 items-center gap-2">
		<h1 class={cn('min-w-0 wrap-anywhere', pageHeadingTextClass)}>{heading}</h1>
		{#if mark}<RowMark {...mark} />{/if}
	</div>
	{#if addItems}
		<!-- 項目が「編集」だけになる人にも、ペンでなく⋮を出す (→ docs/ui.md「UI 全般」)。 -->
		{#if canEdit || canAdd}
			<div class="-my-0.5 flex shrink-0">
				<RowActionsMenu name={heading}>
					{#if canEdit}
						<DropdownMenu.Item>
							{#snippet child({ props })}
								<!-- eslint-disable svelte/no-navigation-without-resolve -- 呼び出し側で resolve() を使う。 -->
								<a
									href={editHref}
									{...props}
									aria-label={m.browse_heading_edit_label({ title: contentTitle })}
								>
									<PencilIcon />{m.action_edit_page()}
								</a>
								<!-- eslint-enable svelte/no-navigation-without-resolve -->
							{/snippet}
						</DropdownMenu.Item>
					{/if}
					{#if canAdd}{@render addItems()}{/if}
				</RowActionsMenu>
			</div>
		{/if}
	{:else if canEdit}
		<!-- 見出しの行の高さを変えないよう上下を打ち消し、アイコンの右の端を余白の線に揃える。 -->
		<!-- eslint-disable svelte/no-navigation-without-resolve -- 呼び出し側で resolve() を使う。 -->
		<a href={editHref} class={cn(headerIconActionClass, '-my-0.5 -mr-2 shrink-0')}>
			<PencilIcon />
			<span class="sr-only">{m.browse_heading_edit_label({ title: contentTitle })}</span>
		</a>
		<!-- eslint-enable svelte/no-navigation-without-resolve -->
	{/if}
</div>
