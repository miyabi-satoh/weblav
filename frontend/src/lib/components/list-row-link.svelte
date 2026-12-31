<script lang="ts">
	import FilterHighlight from '#lib/components/filter-highlight.svelte';
	import LinkIcon from '@lucide/svelte/icons/link';
	import type { Snippet } from 'svelte';
	import { browseLayout } from '#lib/browse-layout.svelte.ts';
	import type { ViewerFile } from '#lib/file-viewer.svelte.ts';
	import { openViewerItem, type ViewerItem } from '#lib/viewer-items.ts';
	import { formatTimeAgo } from '#lib/format.ts';
	import {
		linkDetail,
		linkDetailOf,
		linkSiteNameOf,
		linkTitleOf,
		opensLinkDetail,
		type LinkDetail
	} from '#lib/link-detail.svelte.ts';
	import { isPlainClick } from '#lib/image-viewer.ts';
	import {
		browseRowClass,
		browseRowPressClass,
		browseRowSubtitleClass,
		browseRowTextClass,
		browseRowTitleClass,
		tileBandClass,
		tileRowTitleClass
	} from '#lib/list-row.ts';
	import ListRowNewTab from '#lib/components/list-row-new-tab.svelte';
	import ListRowIcon from '#lib/components/list-row-icon.svelte';
	import RowLocationButton from '#lib/components/row-location.svelte';
	import SeparatedText from '#lib/components/separated-text.svelte';
	import * as m from '#lib/paraglide/messages.js';
	import type { RowLocation } from '#lib/row-location.ts';
	import type { RowMark as Mark } from '#lib/row-marks.ts';
	import RowMark from '#lib/components/row-mark.svelte';
	import type { components } from '#lib/api/schema.js';

	type LinkPreview = components['schemas']['LinkPreview'];

	// リンクの行。リストではほかの行と同じ高さで、タイルでは大きい画像のカードにする (→ docs/ui.md「リンクのカード」)。
	// 画像とアイコンはサーバーが取って縮めたもので、見る側の端末は外のサイトにつながない。
	let {
		href,
		title,
		description,
		location,
		preview,
		mark,
		viewer,
		details,
		trailing
	}: {
		href: string;
		/** 省くと、ページのタイトル (無ければホスト名) を出す。 */
		title?: string;
		/** 配列なら「·」で区切って並べる。 */
		description?: string | string[] | null;
		/** 検索の結果の、どこにあるか。説明の前に置く。 */
		location?: RowLocation;
		preview?: LinkPreview | null;
		/** 見え方のマーク。リストは右端 (⋮の左)、タイルは場所と説明の段の頭に置く。 */
		mark?: Mark;
		/**
		 * 動画サイトの動画なら、ビューアーで開くもの (→ docs/ui.md「動画サイトの埋め込み」)。
		 * 修飾キーなしのクリックだけをビューアーに回し、ほかは元の URL を新しいタブで開く。
		 */
		viewer?: { file: ViewerFile; items: ViewerItem[] };
		/** 開いた一覧に並ぶ、詳しい表示を出すリンクと、その中のこの行の位置。詳しい表示で前後へ移るのに使う。 */
		details?: { items: LinkDetail[]; index: number };
		/** 行の右端に置くもの (⋮ のメニュー)。 */
		trailing?: Snippet;
	} = $props();

	// ビューアーで開かないリンクは、詳しい表示を挟んでから新しいタブで開く (→ docs/ui.md「リンクのカード」)。
	// LAN の URL はサーバーが取りに行かず見せるものが無いので、今までどおり直接開く。
	let opensDetail = $derived(opensLinkDetail(href, !!viewer));

	function handleClick(event: MouseEvent) {
		if (!isPlainClick(event)) return;
		if (viewer) {
			event.preventDefault();
			void openViewerItem({ type: 'file', file: viewer.file }, viewer.items);
		} else if (opensDetail) {
			event.preventDefault();
			if (details && details.index >= 0) linkDetail.show(details.items, details.index);
			else linkDetail.show([linkDetailOf({ href, title, description, preview })], 0);
		}
	}

	let hasDescription = $derived(
		Array.isArray(description) ? description.length > 0 : !!description
	);

	let siteName = $derived(linkSiteNameOf(href, preview));
	let shownTitle = $derived(linkTitleOf(href, title, preview));
	let timeAgo = $derived(formatTimeAgo(preview?.updatedAt));

	// 読めなかったときの preview を覚える。取り直しの答えで差し替わったら、同じ URL でも改めて読みに行く。
	// サーバーが消えた画像を取り直し、同じ名前で置き直していることがあるため。
	// 差し替わったかを同一性で見るので、proxy にしない。
	let failedImage = $state.raw<LinkPreview | null>(null);
	let failedIcon = $state.raw<LinkPreview | null>(null);
	let imageUrl = $derived(failedImage === preview ? undefined : (preview?.imageUrl ?? undefined));
	let iconUrl = $derived(failedIcon === preview ? undefined : (preview?.iconUrl ?? undefined));
</script>

<!-- リストでは場所と説明もこの段の末尾に置く。リンクの行だけ3段になって背が高くならないようにするため。 -->
{#snippet meta(withDetails: boolean)}
	<!-- サイトのアイコンは、隣のサイト名が何かを伝えるので、読み上げでは飛ばす。
	     リストで `grow` にするのは、サイト名の上限の半分 (`max-w-1/2`) を、中身の幅でなく行の幅で測るため。 -->
	<span class={['flex min-w-0 items-center gap-1.5', withDetails && 'grow']}>
		{#if iconUrl}
			<img
				src={iconUrl}
				alt=""
				loading="lazy"
				decoding="async"
				class="size-4 shrink-0 rounded-xs"
				onerror={() => (failedIcon = preview ?? null)}
			/>
		{/if}
		<span class={['truncate', withDetails && (location || hasDescription) && 'max-w-1/2']}>
			{siteName}
		</span>
		{#if timeAgo}
			<span aria-hidden="true">·</span>
			<span class="shrink-0">{timeAgo}</span>
		{/if}
		{#if withDetails}
			{@render rowDetails(true)}
		{/if}
	</span>
{/snippet}

<!-- 場所と説明。1行に収め、場所は親を残して切る。`lead` は、前に並ぶもの (サイト名など) があるか。 -->
{#snippet rowDetails(lead: boolean)}
	{#if location}
		{#if lead}<span aria-hidden="true">·</span>{/if}
		<RowLocationButton {location} clip />
	{/if}
	{#if hasDescription}
		{#if lead || location}<span aria-hidden="true">·</span>{/if}
		<span class="min-w-0 truncate"><SeparatedText text={description ?? ''} /></span>
	{/if}
{/snippet}

<!-- ページの中で開く行 (ビューアー・詳しい表示) には、ファイルの行と同じく新規タブの印を付けない (→ docs/ui.md「PDF・動画・テキストのビューアー」)。 -->
{#snippet titleLink(titleClass: string)}
	<a
		{href}
		class={browseRowPressClass()}
		target="_blank"
		rel="external noopener noreferrer"
		onclick={handleClick}
	>
		{#if !viewer && !opensDetail}
			<ListRowNewTab>
				<span class={titleClass}><FilterHighlight text={shownTitle} /></span>
			</ListRowNewTab>
			<span class="sr-only">{m.contents_opens_in_new_tab()}</span>
		{:else}
			<span class={titleClass}><FilterHighlight text={shownTitle} /></span>
		{/if}
	</a>
{/snippet}

{#if browseLayout.tile}
	<div class={browseRowClass()}>
		<span class={tileBandClass}>
			{#if imageUrl}
				<!-- 行のタイトルが何の画像かを伝えるので、読み上げでは飛ばす。 -->
				<img
					src={imageUrl}
					alt=""
					loading="lazy"
					decoding="async"
					class="size-full object-cover"
					onerror={() => (failedImage = preview ?? null)}
				/>
			{:else}
				<LinkIcon class="size-10 text-sub-foreground" strokeWidth={1.5} />
			{/if}
		</span>
		<span class={browseRowTextClass()}>
			{@render titleLink(tileRowTitleClass)}
			{#if mark || location || hasDescription}
				<span class="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
					{#if mark}<RowMark {...mark} compact={false} />{/if}
					{@render rowDetails(!!mark)}
				</span>
			{/if}
			<span class="flex items-center gap-2 text-xs text-muted-foreground">
				{@render meta(false)}
			</span>
		</span>
		{@render trailing?.()}
	</div>
{:else}
	<div class={browseRowClass()}>
		<ListRowIcon
			icon={LinkIcon}
			thumbnail={imageUrl ? { src: imageUrl, original: href } : undefined}
		/>
		<span class={browseRowTextClass()}>
			{@render titleLink(browseRowTitleClass())}
			<span class={[browseRowSubtitleClass(), 'flex']}>{@render meta(true)}</span>
		</span>
		{#if mark}
			<RowMark {...mark} />
		{/if}
		{@render trailing?.()}
	</div>
{/if}
