<script lang="ts" module>
	import type { components } from '#lib/api/schema.js';
	import type { FileSource } from '#lib/file-source.ts';
	import type { RowLocation } from '#lib/row-location.ts';

	type FolderEntry = components['schemas']['FolderEntry'];
	type ListedTitle = components['schemas']['ListedTitle'];

	/** 1行分。検索では、ほかのフォルダーの行も並ぶので、行ごとにどこのものかを持つ。 */
	export type FolderEntryRow = {
		/** フォルダーのコンテンツか共有か。 */
		source: FileSource;
		/** `source` の一番上からの相対パス。エントリ自身の名前まで含む。 */
		path: string;
		entry: FolderEntry;
		/** 検索の結果の、どこにあるか。2段目に出す。省くと、ファイルの大きさと更新日時を出す。 */
		location?: RowLocation;
		/**
		 * 検索で、一覧の表示の索引で当たった行の表示タイトルと軸の値。名前の代わりにタイトルを出し、
		 * 2段目の場所の後ろに軸の値を出す。当たったのがファイル名でなく、表示タイトルと軸の値のため。
		 */
		listed?: ListedTitle | null;
		/** 中の HTML をページとして開くフォルダーの行か。HTML の行を、ビューアーでなく新しいタブで開く。 */
		htmlPages?: boolean;
		/** 2段目の頭に置く短い印 (共有の中の「掲載中」)。 */
		badge?: string;
		/**
		 * シンボリックリンクの行 (共有の中だけ)。`href` は先を含む共有の画面で、開けなければ省く。
		 * 開くだけの行にし、選べない (→ docs/ui.md「共有の中の画面」)。
		 */
		symlink?: { href?: string };
	};

	/** 行に出す名前。 */
	function folderEntryTitle(row: FolderEntryRow): string {
		return row.listed?.title ?? row.entry.name;
	}
</script>

<script lang="ts">
	import type { Snippet } from 'svelte';
	import FilterHighlight from '#lib/components/filter-highlight.svelte';
	import { listFilter } from '#lib/list-filter.svelte.ts';
	import ListFilterEmpty from '#lib/components/list-filter-empty.svelte';
	import ListCountRow from '#lib/components/list-count-row.svelte';
	import { htmlPagesHref } from '#lib/api/urls.ts';
	import { contentTypeIcon } from '#lib/content-types.ts';
	import { sourceDownloadHref, sourceKey, sourceThumbnailHref } from '#lib/file-source.ts';
	import type { ContentLocation } from '#lib/content-location.ts';
	import { formatByteSize, formatDate } from '#lib/format.ts';
	import * as m from '#lib/paraglide/messages.js';
	import {
		isAudioFileName,
		isHtmlFileName,
		isLinksFileName,
		viewerFileKind
	} from '#lib/file-kind.ts';
	import { LinksFileIcon } from '#lib/links-file.ts';
	import type { ViewerFile } from '#lib/file-viewer.svelte.ts';
	import type { Track } from '#lib/now-playing.svelte.ts';
	import type { ViewerImage } from '#lib/image-viewer.ts';
	import { findViewerItem, viewerItems } from '#lib/viewer-items.ts';
	import { providePreviewSource } from '#lib/preview-url.svelte.ts';
	import {
		browseItemClass,
		browseListClass,
		browseRowClass,
		browseRowPressClass,
		browseRowTextClass,
		browseRowTitleClass,
		rowCheckboxSlotClass,
		type RowThumbnail
	} from '#lib/list-row.ts';
	import ListRowIcon from '#lib/components/list-row-icon.svelte';
	import ListRowPlayButton from '#lib/components/list-row-play-button.svelte';
	import ListRowImageLink from '#lib/components/list-row-image-link.svelte';
	import ListRowFileLink from '#lib/components/list-row-file-link.svelte';
	import ListRowDownloadLink from '#lib/components/list-row-download-link.svelte';
	import ListRowSubtitle from '#lib/components/list-row-subtitle.svelte';
	import EntrySelectionBar from '#lib/components/entry-selection-bar.svelte';
	import { Checkbox } from '#lib/components/ui/checkbox/index.ts';
	import type { EntrySelection } from '#lib/entry-selection.svelte.ts';
	import { browseLayout } from '#lib/browse-layout.svelte.ts';
	import { cn } from '#lib/utils.ts';
	import FileIcon from '@lucide/svelte/icons/file';
	import FileSymlinkIcon from '@lucide/svelte/icons/file-symlink';
	import FolderIcon from '@lucide/svelte/icons/folder';
	import FolderSymlinkIcon from '@lucide/svelte/icons/folder-symlink';

	// フォルダーの一覧 (`/folders/[id]`)・共有の一覧 (`/shares/[id]`)・検索の結果で使う、フォルダーの中のファイル・ディレクトリの行。
	// 押したときの動きをどの画面でも揃えるため、種類ごとの描き分けをここに集める。
	let {
		rows: allRows,
		dirHref,
		linksHref,
		previewKey = (row) => row.path,
		trailing,
		count = false,
		selection,
		selectionActions
	}: {
		rows: FolderEntryRow[];
		dirHref: (row: FolderEntryRow) => string;
		/**
		 * リンクの一覧のファイルを開く画面への href。開く画面が無い行 (共有の中) では `undefined` を返し、
		 * ほかのテキストのファイルと同じくビューアーで開く。
		 */
		linksHref: (row: FolderEntryRow) => string | undefined;
		/**
		 * URL の `preview` に持つ、行の見分け (→ #lib/preview-url.svelte.ts)。省くと、入れ物の一番上からのパス。
		 * ほかのフォルダーの行も並ぶ画面 (検索の結果) は、入れ物も含めて重ならないものを渡す。
		 */
		previewKey?: (row: FolderEntryRow) => string;
		/** 行の右端に置くもの (書き換えられる人の ⋮ メニュー)。 */
		trailing?: Snippet<[FolderEntryRow]>;
		/** 一覧の頭に件数の行を出す。検索の結果では、区画の見出しに件数があるので出さない。 */
		count?: boolean;
		/** いくつか選んでまとめて操作できる一覧にする (件数の行に「選択」を出す)。`selectionActions` と一緒に渡す。 */
		selection?: EntrySelection;
		/** 選んだ行への操作 (→ entry-selection-bar.svelte)。 */
		selectionActions?: Snippet<[FolderEntryRow[], boolean]>;
	} = $props();

	// ページ内の絞り込みが置かれていれば、タイトルで行を絞る (→ docs/ui.md「一覧の絞り込み」)。
	const filter = listFilter();
	let rows = $derived(filter ? filter.apply(allRows, folderEntryTitle) : allRows);
	// シンボリックリンクの行は、この一覧の中身として鳴らす・ビューアーで送る・選ぶ対象にしない。
	let ownRows = $derived(rows.filter((row) => !row.symlink));
	function downloadHref(row: FolderEntryRow): string {
		return sourceDownloadHref(row.source, row.path);
	}

	/** Markdown のプレビューが相対パスを解決する場所。 */
	function location(row: FolderEntryRow): ContentLocation {
		return { path: row.path, src: (path) => sourceDownloadHref(row.source, path) };
	}

	/** 画像でない行に縮小画像を出すなら、その URL (→ docs/ui.md「画像のプレビュー」)。 */
	function rowThumbnail(row: FolderEntryRow): RowThumbnail | undefined {
		if (!row.entry.thumbnail) return undefined;
		return {
			src: sourceThumbnailHref(row.source, row.path),
			original: downloadHref(row)
		};
	}

	/** ページとして開く HTML の行なら、その URL。 */
	function pageHref(row: FolderEntryRow): string | undefined {
		if (!row.htmlPages || row.entry.isDir || !isHtmlFileName(row.entry.name)) return undefined;
		return htmlPagesHref(row.source.id, row.path);
	}

	function toTrack(row: FolderEntryRow): Track {
		return { src: downloadHref(row), title: folderEntryTitle(row) };
	}

	// 続けて鳴らすのは、この一覧の中の音声。
	let audioQueue = $derived(
		ownRows.filter((row) => !row.entry.isDir && isAudioFileName(row.entry.name)).map(toTrack)
	);

	/** 画像の行なら、ビューアーに渡す形。大きさが分からない (読めない) 画像は普通のファイルの行にする。 */
	function toViewerImage(row: FolderEntryRow): ViewerImage | undefined {
		if (row.entry.isDir || !row.entry.image) return undefined;
		return {
			src: downloadHref(row),
			thumbnailSrc: sourceThumbnailHref(row.source, row.path),
			width: row.entry.image.width,
			height: row.entry.image.height,
			title: folderEntryTitle(row),
			location: location(row)
		};
	}

	/** PDF・動画・テキストなど、ビューアーで開く行なら、ビューアーに渡す形 (→ docs/ui.md「PDF・動画・テキストのビューアー」)。 */
	function toViewerFile(row: FolderEntryRow): ViewerFile | undefined {
		if (pageHref(row) !== undefined) return undefined;
		const kind = row.entry.isDir
			? undefined
			: viewerFileKind(row.entry.name, row.entry.isText, linksHref(row) !== undefined);
		if (!kind) return undefined;
		return {
			src: downloadHref(row),
			title: folderEntryTitle(row),
			fileName: row.entry.name,
			kind,
			thumbnail: rowThumbnail(row),
			location: location(row)
		};
	}

	let viewerList = $derived(viewerItems(ownRows, toViewerImage, toViewerFile, previewKey));
	providePreviewSource((key) => findViewerItem(viewerList, key));
</script>

{#snippet entryTitle(row: FolderEntryRow)}
	<span class={browseRowTitleClass(true)}><FilterHighlight text={folderEntryTitle(row)} /></span>
	<!-- 見た目ではアイコンだけで区別するので、読み上げには言葉で伝える。 -->
	{#if row.symlink}<span class="sr-only">{m.shares_symlink_label()}</span>{/if}
{/snippet}

{#snippet entrySubtitle(row: FolderEntryRow)}
	{const entry = $derived(row.entry)}
	<ListRowSubtitle
		prefix={row.badge}
		location={row.location}
		text={
			row.symlink && row.symlink.href === undefined
				? [m.shares_symlink_closed()]
				: row.listed
					? row.listed.subtitle
					: row.location || entry.isDir
						? undefined
						: [formatByteSize(entry.size), formatDate(entry.modifiedAt)].filter(
								(part) => part !== ''
							)
		}
	/>
{/snippet}

<!-- シンボリックリンクの行。開けないものは押せない行にし、選んでいる間はどれも選べない形で残す。 -->
{#snippet symlinkRow(row: FolderEntryRow, href: string | undefined, selecting: boolean)}
	{const pressable = $derived(href !== undefined && !selecting)}
	<div class={cn(browseRowClass(true), !pressable && 'hover:bg-background')}>
		{#if selecting}
			<span class={rowCheckboxSlotClass()}>
				<Checkbox disabled aria-label={folderEntryTitle(row)} />
			</span>
		{/if}
		<ListRowIcon icon={row.entry.isDir ? FolderSymlinkIcon : FileSymlinkIcon} compact />
		<span class={[browseRowTextClass(), !pressable && 'text-muted-foreground']}>
			{#if pressable}
				<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- withQuery() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」) -->
				<a {href} class={browseRowPressClass()}>{@render entryTitle(row)}</a>
			{:else}
				{@render entryTitle(row)}
			{/if}
			{@render entrySubtitle(row)}
		</span>
	</div>
{/snippet}

<!-- 押すとその画面を開く行 (フォルダー・リンクの一覧のファイル)。 -->
{#snippet linkRow(row: FolderEntryRow, icon: typeof FolderIcon, href: string)}
	<div class={browseRowClass(true)}>
		<ListRowIcon {icon} compact />
		<span class={browseRowTextClass()}>
			<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- withQuery() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」) -->
			<a {href} class={browseRowPressClass()}>{@render entryTitle(row)}</a>
			{@render entrySubtitle(row)}
		</span>
		{@render trailing?.(row)}
	</div>
{/snippet}

{#snippet trailingSlot(row: FolderEntryRow)}{@render trailing?.(row)}{/snippet}

<!-- 選んでいる間の行。どこを押しても選ぶ・外すになり、開く・再生する・⋮ は出さない (スマートフォンで押し間違えないため)。 -->
{#snippet selectableRow(row: FolderEntryRow, selection: EntrySelection, image?: ViewerImage)}
	{const selected = $derived(selection.has(row.path))}
	<label
		class={cn(
			browseRowClass(true),
			'cursor-pointer select-none',
			// 差し色の塗りは再生中の行のマークなので使わない。タイルは枠で示す。
			selected && (browseLayout.tile ? 'ring-2 ring-primary' : 'bg-muted hover:bg-muted')
		)}
	>
		<span class={rowCheckboxSlotClass()}>
			<Checkbox
				bind:checked={() => selected, (checked) => selection.set(row.path, checked)}
				aria-label={folderEntryTitle(row)}
			/>
		</span>
		<ListRowIcon
			icon={row.entry.isDir ? FolderIcon : FileIcon}
			play={!row.entry.isDir && isAudioFileName(row.entry.name)}
			thumbnail={image ? { src: image.thumbnailSrc, original: image.src } : rowThumbnail(row)}
			compact
		/>
		<span class={browseRowTextClass()}>
			{@render entryTitle(row)}
			{@render entrySubtitle(row)}
		</span>
	</label>
{/snippet}

{#if count && allRows.length > 0}
	{const shown = $derived(filter?.active ? rows.length : undefined)}
	{#if selection && selectionActions}
		<EntrySelectionBar
			{selection}
			rows={ownRows}
			total={allRows.length}
			{shown}
			actions={selectionActions}
		/>
	{:else}
		<ListCountRow total={allRows.length} {shown} />
	{/if}
{/if}

{#if filter?.active && rows.length === 0}
	<ListFilterEmpty />
{:else}
	<ul class={browseListClass()}>
		{#each rows as row (`${sourceKey(row.source)}:${row.path}`)}
			{const image = $derived(toViewerImage(row))}
			{const viewerFile = $derived(toViewerFile(row))}
			{const page = $derived(pageHref(row))}
			{const links = $derived(
				!row.entry.isDir && isLinksFileName(row.entry.name) ? linksHref(row) : undefined
			)}
			<li class={browseItemClass()}>
				{#if row.symlink}
					{@render symlinkRow(row, row.symlink.href, selection?.active ?? false)}
				{:else if selection?.active}
					{@render selectableRow(row, selection, image)}
				{:else if row.entry.isDir}
					{@render linkRow(row, FolderIcon, dirHref(row))}
				{:else if links !== undefined}
					{@render linkRow(row, LinksFileIcon, links)}
				{:else if isAudioFileName(row.entry.name)}
					<ListRowPlayButton track={toTrack(row)} queue={audioQueue} compact>
						{@render entryTitle(row)}
						{#snippet subtitle()}{@render entrySubtitle(row)}{/snippet}
						{#snippet trailing()}{@render trailingSlot(row)}{/snippet}
					</ListRowPlayButton>
				{:else if image}
					<ListRowImageLink {image} items={viewerList} compact>
						{@render entryTitle(row)}
						{#snippet subtitle()}{@render entrySubtitle(row)}{/snippet}
						{#snippet trailing()}{@render trailingSlot(row)}{/snippet}
					</ListRowImageLink>
				{:else if viewerFile}
					<ListRowFileLink file={viewerFile} items={viewerList} compact>
						{@render entryTitle(row)}
						{#snippet subtitle()}{@render entrySubtitle(row)}{/snippet}
						{#snippet trailing()}{@render trailingSlot(row)}{/snippet}
					</ListRowFileLink>
				{:else if page !== undefined}
					<ListRowDownloadLink href={page} icon={contentTypeIcon('folder', 'html')} compact>
						{@render entryTitle(row)}
						{#snippet subtitle()}{@render entrySubtitle(row)}{/snippet}
						{#snippet trailing()}{@render trailingSlot(row)}{/snippet}
					</ListRowDownloadLink>
				{:else}
					<ListRowDownloadLink href={downloadHref(row)} thumbnail={rowThumbnail(row)} compact>
						{@render entryTitle(row)}
						{#snippet subtitle()}{@render entrySubtitle(row)}{/snippet}
						{#snippet trailing()}{@render trailingSlot(row)}{/snippet}
					</ListRowDownloadLink>
				{/if}
			</li>
		{/each}
	</ul>
{/if}
