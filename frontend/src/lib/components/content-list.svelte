<script lang="ts">
	import FilterHighlight from '#lib/components/filter-highlight.svelte';
	import { listFilter } from '#lib/list-filter.svelte.ts';
	import ListFilterEmpty from '#lib/components/list-filter-empty.svelte';
	import ListCountRow from '#lib/components/list-count-row.svelte';
	import { resolve } from '$app/paths';
	import FileIcon from '@lucide/svelte/icons/file';
	import PlusIcon from '@lucide/svelte/icons/plus';
	import TrashIcon from '@lucide/svelte/icons/trash';
	import { refreshAll } from '$app/navigation';
	import { tick } from 'svelte';
	import { client } from '#lib/api/client.ts';
	import { fetchContentDialogData } from '#lib/content-dialog-data.ts';
	import { visibilityMark } from '#lib/row-marks.ts';
	import RowMark from '#lib/components/row-mark.svelte';
	import RowActionsMenu from '#lib/components/row-actions-menu.svelte';
	import RowEditMenuItem from '#lib/components/row-edit-menu-item.svelte';
	import ContentCreateDialog from '#lib/components/content-create-dialog.svelte';
	import ContentDeleteDialog from '#lib/components/content-delete-dialog.svelte';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import {
		contentDownloadHref,
		contentRemoteHref,
		contentThumbnailHref,
		htmlPagesHref
	} from '#lib/api/urls.ts';
	import { byIdMap } from '#lib/content-tree.ts';
	import { contentTypeIcon } from '#lib/content-types.ts';
	import {
		isAudioFileName,
		isLinksFileName,
		remoteFile,
		remoteFileKind,
		viewerFileKind
	} from '#lib/file-kind.ts';
	import { linksFileHref, LinksFileIcon } from '#lib/links-file.ts';
	import { RefreshedLinkPreviews } from '#lib/link-previews.svelte.ts';
	import type { ViewerFile } from '#lib/file-viewer.svelte.ts';
	import type { Track } from '#lib/now-playing.svelte.ts';
	import type { ViewerImage } from '#lib/image-viewer.ts';
	import { linkDetailOf, opensLinkDetail } from '#lib/link-detail.svelte.ts';
	import { findViewerItem, viewerItems } from '#lib/viewer-items.ts';
	import { providePreviewSource } from '#lib/preview-url.svelte.ts';
	import { browseLayout } from '#lib/browse-layout.svelte.ts';
	import { videoEmbedUrl } from '#lib/video-embed.ts';
	import {
		browseItemClass,
		browseListClass,
		browseRowClass,
		browseRowPressClass,
		browseRowTextClass,
		browseRowTitleClass,
		rowMenuSlotClass,
		type RowThumbnail
	} from '#lib/list-row.ts';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import ListRowIcon from '#lib/components/list-row-icon.svelte';
	import ListRowPlayButton from '#lib/components/list-row-play-button.svelte';
	import ListRowImageLink from '#lib/components/list-row-image-link.svelte';
	import ListRowFileLink from '#lib/components/list-row-file-link.svelte';
	import ListRowDownloadLink from '#lib/components/list-row-download-link.svelte';
	import ListRowLink from '#lib/components/list-row-link.svelte';
	import ListRowSubtitle from '#lib/components/list-row-subtitle.svelte';
	import * as m from '#lib/paraglide/messages.js';
	import type { RowLocation } from '#lib/row-location.ts';
	import type { components } from '#lib/api/schema.js';

	type ContentEntry = components['schemas']['ContentResponse'];
	type LinkEntry = Extract<ContentEntry, { type: 'link' }>;

	// トップページ(`/`)・`/groups/[id]`・`/hidden`・検索の結果で使う一覧。どれか1つの画面だけの改修で
	// ほかが古びるのを防ぐため、コンテンツ種別ごとの表示分岐をここに集約する。
	let {
		entries: allEntries,
		subtitle = (content) => content.description,
		location,
		actions = false,
		baseline = 'public',
		count = false
	}: {
		entries: ContentEntry[];
		/** 行の2段目。省くと説明を出す。検索では、説明で当たった行だけに説明を出す。 */
		subtitle?: (content: ContentEntry) => string | null | undefined;
		/** 検索の結果の、どこにあるか。2段目の、説明の前に出す。 */
		location?: (content: ContentEntry) => RowLocation | undefined;
		/** 書き換えられる行 (`canEdit`) に、管理画面の一覧と同じ⋮を出す。ホーム・グループ・非表示の一覧で使う。 */
		actions?: boolean;
		/** その画面がもう示している見え方。これより狭い行にだけマークを出す。 */
		baseline?: components['schemas']['Visibility'];
		/** 一覧の頭に件数の行を出す。検索の結果 (区画の見出しに件数がある) では出さない。 */
		count?: boolean;
	} = $props();

	// ページ内の絞り込みが置かれていれば、タイトルで行を絞る (→ docs/ui.md「一覧の絞り込み」)。
	const filter = listFilter();
	let entries = $derived(filter ? filter.apply(allEntries, (item) => item.title) : allEntries);

	/**
	 * URL のファイルを指す link コンテンツなら、その種類とファイル名。サーバーの中継で、ファイルと同じ行・ビューアーで開く
	 * (→ docs/ui.md「URL のファイル」)。URL の拡張子で決まらないものは、取り直したリンクの情報で後から決まることがある。
	 */
	function remoteOf(content: ContentEntry) {
		return content.type === 'link'
			? remoteFile(content.url, previewOf(content)?.fileName)
			: undefined;
	}

	function previewOf(content: LinkEntry) {
		return refreshed.get(content.url) ?? content.preview;
	}

	function isAudioContent(content: ContentEntry): boolean {
		return (
			(content.type === 'file' && !content.missing && isAudioFileName(content.fileName)) ||
			remoteOf(content)?.kind === 'audio'
		);
	}

	function toTrack(content: ContentEntry): Track {
		if (content.type === 'link') {
			return { src: contentRemoteHref(content.id), title: content.title, originalUrl: content.url };
		}
		return { src: contentDownloadHref(content.id), title: content.title };
	}

	let audioQueue = $derived(entries.filter(isAudioContent).map(toTrack));

	/** 画像のファイルの行なら、ビューアーに渡す形。大きさが分からない (読めない) 画像は普通のファイルの行にする。 */
	function toViewerImage(content: ContentEntry): ViewerImage | undefined {
		if (content.type !== 'file' || content.missing || !content.image) return undefined;
		return {
			src: contentDownloadHref(content.id),
			thumbnailSrc: contentThumbnailHref(content.id),
			width: content.image.width,
			height: content.image.height,
			title: content.title
		};
	}

	/** 画像でないファイルの行に縮小画像を出すなら、その URL (→ docs/ui.md「画像のプレビュー」)。 */
	function rowThumbnail(content: ContentEntry): RowThumbnail | undefined {
		if (content.type !== 'file' || !content.thumbnail) return undefined;
		return { src: contentThumbnailHref(content.id), original: contentDownloadHref(content.id) };
	}

	/** PDF・動画・テキストなど、ビューアーで開くファイルの行なら、ビューアーに渡す形 (→ docs/ui.md「PDF・動画・テキストのビューアー」)。 */
	function toViewerFile(content: ContentEntry): ViewerFile | undefined {
		const embed = toViewerEmbed(content);
		if (embed) return embed;
		const remote = remoteOf(content);
		if (content.type === 'link' && remote && remote.kind !== 'audio') {
			return {
				src: contentRemoteHref(content.id),
				title: content.title,
				fileName: remote.fileName,
				kind: remote.kind,
				originalUrl: content.url
			};
		}
		// 先が無いショートカットはビューアーに渡さず、開いて「見つかりません」を出す (→ docs/folders.md「ショートカット」)。
		if (content.type !== 'file' || content.missing) return undefined;
		const kind = viewerFileKind(content.fileName, content.isText);
		if (!kind) return undefined;
		return {
			src: contentDownloadHref(content.id),
			title: content.title,
			fileName: content.fileName,
			kind,
			thumbnail: rowThumbnail(content)
		};
	}

	// URL の `preview` には、コンテンツの番号を持つ (→ #lib/preview-url.svelte.ts)。
	let viewerList = $derived(
		viewerItems(entries, toViewerImage, toViewerFile, (content) => String(content.id))
	);
	providePreviewSource((key) => findViewerItem(viewerList, key));

	/**
	 * 動画サイトの動画を指す link コンテンツなら、ビューアーに渡す形 (→ docs/ui.md「動画サイトの埋め込み」)。
	 * 行はリンクのカードのまま置き、サムネイルと題名を出す。
	 */
	function toViewerEmbed(content: ContentEntry): ViewerFile | undefined {
		if (!isLinkCard(content)) return undefined;
		const src = videoEmbedUrl(content.url);
		if (!src) return undefined;
		return { src, title: content.title, fileName: '', kind: 'embed', originalUrl: content.url };
	}

	/** リンクのカードで出す link コンテンツ。URL のファイルはファイルの行で出す。 */
	function isLinkCard(content: ContentEntry): content is LinkEntry {
		return content.type === 'link' && !remoteOf(content);
	}

	// リンクのカードは覚えている情報ですぐ出し、サーバーに取り直しを頼んだ答えで差し替える
	// (→ docs/ui.md「リンクのカード」)。取り直せなくても、覚えている情報のまま出しておけば足りる。
	// 頼むのは URL の拡張子で開き方の決まらないリンク。答えでファイルの行に変わったものも頼む先から外さない
	// (外すと頼み直しで答えが消え、カードに戻るため)。
	const refreshed = new RefreshedLinkPreviews(() => {
		const contentIds = entries
			.filter((entry) => entry.type === 'link' && !remoteFileKind(entry.url))
			.map((entry) => entry.id);
		return contentIds.length === 0 ? undefined : { contentIds };
	});

	// 詳しい表示で前後へ移る、詳しい表示を出すリンクの並び (→ docs/ui.md「リンクのカード」)。
	let linkDetailEntries = $derived(
		entries
			.filter(isLinkCard)
			.filter((content) => opensLinkDetail(content.url, !!toViewerFile(content)))
	);
	let linkDetails = $derived(
		linkDetailEntries.map((content) =>
			linkDetailOf({
				href: content.url,
				title: content.title,
				description: subtitle(content),
				preview: previewOf(content)
			})
		)
	);
	let linkDetailIndex = $derived(
		new Map(linkDetailEntries.map((content, index) => [content.id, index]))
	);

	const errorDialog = new ErrorDialogState();
	type AdminContent = components['schemas']['AdminContentResponse'];
	// 窓が使う管理画面の一覧。押したときに取る (閲覧の応答には祖先の公開範囲が無いため)。
	let contents = $state.raw<AdminContent[]>([]);
	let contentById = $derived(byIdMap(contents));
	let deletingContent = $state<AdminContent | null>(null);
	let hasSharedFolders = $state(false);
	let createDialog = $state<ReturnType<typeof ContentCreateDialog>>();
	let loading = $state(false);

	async function openAction(content: ContentEntry, action: 'create' | 'delete') {
		if (loading) return;
		loading = true;
		try {
			if (action === 'create') {
				const data = await fetchContentDialogData(errorDialog);
				if (!data) return;
				contents = data.contents;
				hasSharedFolders = data.hasSharedFolders;
			} else {
				const result = await errorDialog.attempt(() => client.GET('/api/v1/contents/manage'));
				if (!result?.data) return;
				contents = result.data;
			}
			const target = contents.find((entry) => entry.id === content.id);
			if (!target) return;
			if (action === 'delete') deletingContent = target;
			else {
				await tick();
				createDialog?.start(target);
			}
		} finally {
			loading = false;
		}
	}
</script>

{#snippet rowMenu(content: ContentEntry)}
	{#if actions && content.canEdit}
		<span class={rowMenuSlotClass()}>
			<RowActionsMenu name={content.title}>
				{#if content.type === 'group' && content.canAdd}
					<DropdownMenu.Item onSelect={() => openAction(content, 'create')}>
						<PlusIcon />{m.contents_menu_add_inside()}
					</DropdownMenu.Item>
				{/if}
				<RowEditMenuItem href={resolve('/contents/[id]', { id: String(content.id) })} />
				<DropdownMenu.Item variant="destructive" onSelect={() => openAction(content, 'delete')}>
					<TrashIcon />{m.action_delete()}
				</DropdownMenu.Item>
			</RowActionsMenu>
		</span>
	{/if}
{/snippet}

{#snippet rowTitle(content: ContentEntry)}
	<span class={browseRowTitleClass()}><FilterHighlight text={content.title} /></span>
{/snippet}

<!-- 見え方が画面より狭い行のマーク (→ docs/ui.md「UI 全般」)。タイルは幅が狭いので2段目の頭に置く。 -->
{#snippet rowSubtitle(content: ContentEntry)}
	<ListRowSubtitle
		mark={browseLayout.tile ? visibilityMark(content.effectiveVisibility, baseline) : undefined}
		location={location?.(content)}
		text={subtitle(content)}
	/>
{/snippet}

<!-- 行の右端。マークの右に ⋮ を置く。 -->
{#snippet rowTrailing(content: ContentEntry)}
	{const mark = $derived(visibilityMark(content.effectiveVisibility, baseline))}
	{#if mark && !browseLayout.tile}
		<RowMark {...mark} />
	{/if}
	{@render rowMenu(content)}
{/snippet}

{#if count && allEntries.length > 0}
	<ListCountRow total={allEntries.length} shown={filter?.active ? entries.length : undefined} />
{/if}

{#if filter?.active && entries.length === 0}
	<ListFilterEmpty />
{:else}
	<ul class={browseListClass()}>
		{#each entries as content (content.id)}
			{const image = $derived(toViewerImage(content))}
			{const viewerFile = $derived(toViewerFile(content))}
			<li class={browseItemClass()}>
				{#if isLinkCard(content)}
					<ListRowLink
						href={content.url}
						title={content.title}
						description={subtitle(content)}
						location={location?.(content)}
						preview={previewOf(content)}
						mark={visibilityMark(content.effectiveVisibility, baseline)}
						viewer={viewerFile && { file: viewerFile, items: viewerList }}
						details={{ items: linkDetails, index: linkDetailIndex.get(content.id) ?? -1 }}
					>
						{#snippet trailing()}{@render rowMenu(content)}{/snippet}
					</ListRowLink>
				{:else if content.type === 'file' && content.missing}
					<!-- 先が無いショートカット。行は残し、押すとその場で「見つかりません」と伝える (→ docs/folders.md「ショートカット」)。 -->
					<div class={browseRowClass()}>
						<ListRowIcon icon={FileIcon} />
						<span class={browseRowTextClass()}>
							<button
								type="button"
								class={[browseRowPressClass(), 'block w-full text-left']}
								onclick={() => errorDialog.show(m.contents_shortcut_missing())}
							>
								{@render rowTitle(content)}
							</button>
							{@render rowSubtitle(content)}
						</span>
						{@render rowTrailing(content)}
					</div>
				{:else if content.type === 'folder' && content.htmlPages}
					<ListRowDownloadLink
						href={htmlPagesHref(content.id)}
						icon={contentTypeIcon('folder', 'html')}
					>
						{@render rowTitle(content)}
						{#snippet subtitle()}{@render rowSubtitle(content)}{/snippet}
						{#snippet trailing()}{@render rowTrailing(content)}{/snippet}
					</ListRowDownloadLink>
				{:else if
					content.type === 'folder' ||
					content.type === 'group' ||
					(content.type === 'file' && isLinksFileName(content.fileName))
				}
					<div class={browseRowClass()}>
						{#if content.type === 'file'}
							<ListRowIcon icon={LinksFileIcon} />
						{:else}
							<ListRowIcon icon={contentTypeIcon(content.type)} />
						{/if}
						<span class={browseRowTextClass()}>
							<!-- 一覧の表示を使うフォルダーは、そちらを入口にする (→ docs/folders.md「3つの見せ方」)。 -->
							{#if content.type === 'folder' && content.listView}
								<a
									href={resolve('/archives/[id]', { id: String(content.id) })}
									class={browseRowPressClass()}
								>
									{@render rowTitle(content)}
								</a>
							{:else if content.type === 'folder'}
								<a
									href={resolve('/folders/[id]', { id: String(content.id) })}
									class={browseRowPressClass()}
								>
									{@render rowTitle(content)}
								</a>
							{:else if content.type === 'group'}
								<a
									href={resolve('/groups/[id]', { id: String(content.id) })}
									class={browseRowPressClass()}
								>
									{@render rowTitle(content)}
								</a>
							{:else}
								<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- withQuery() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」) -->
								<a href={linksFileHref(content.id)} class={browseRowPressClass()}>
									{@render rowTitle(content)}
								</a>
							{/if}
							{@render rowSubtitle(content)}
						</span>
						{@render rowTrailing(content)}
					</div>
				{:else if isAudioContent(content)}
					<ListRowPlayButton track={toTrack(content)} queue={audioQueue}>
						{@render rowTitle(content)}
						{#snippet subtitle()}{@render rowSubtitle(content)}{/snippet}
						{#snippet trailing()}{@render rowTrailing(content)}{/snippet}
					</ListRowPlayButton>
				{:else if image}
					<ListRowImageLink {image} items={viewerList}>
						{@render rowTitle(content)}
						{#snippet subtitle()}{@render rowSubtitle(content)}{/snippet}
						{#snippet trailing()}{@render rowTrailing(content)}{/snippet}
					</ListRowImageLink>
				{:else if viewerFile}
					<ListRowFileLink file={viewerFile} items={viewerList}>
						{@render rowTitle(content)}
						{#snippet subtitle()}{@render rowSubtitle(content)}{/snippet}
						{#snippet trailing()}{@render rowTrailing(content)}{/snippet}
					</ListRowFileLink>
				{:else if content.type === 'file'}
					<ListRowDownloadLink
						href={contentDownloadHref(content.id)}
						thumbnail={rowThumbnail(content)}
					>
						{@render rowTitle(content)}
						{#snippet subtitle()}{@render rowSubtitle(content)}{/snippet}
						{#snippet trailing()}{@render rowTrailing(content)}{/snippet}
					</ListRowDownloadLink>
				{/if}
			</li>
		{/each}
	</ul>
{/if}

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
<!-- 窓は行の⋮からしか開かないので、⋮を出さない一覧 (検索の結果など) には置かない。 -->
{#if actions}
	<ContentCreateDialog bind:this={createDialog} {contents} {hasSharedFolders} />
	<ContentDeleteDialog
		bind:content={deletingContent}
		{contents}
		{contentById}
		ondeleted={refreshAll}
	/>
{/if}
