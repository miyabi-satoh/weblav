<script lang="ts">
	import BrowseControls from '#lib/components/browse-controls.svelte';
	import BrowseHeading from '#lib/components/browse-heading.svelte';
	import { provideListFilter } from '#lib/list-filter.svelte.ts';
	import { resolve } from '$app/paths';
	import * as m from '#lib/paraglide/messages.js';
	import { linksFileHref } from '#lib/links-file.ts';
	import { pathCrumbs } from '#lib/breadcrumb.ts';
	import { SORT_OPTIONS, browsePathHref, sortQuery, type BrowseSort } from '#lib/browse-sort.ts';
	import BrowseBreadcrumb from '#lib/components/browse-breadcrumb.svelte';
	import BrowsePathCrumbs from '#lib/components/browse-path-crumbs.svelte';
	import BrowseSortSelect from '#lib/components/browse-sort.svelte';
	import FolderEntryList, { type FolderEntryRow } from '#lib/components/folder-entry-list.svelte';
	import { browseGutterClass, rowMenuSlotClass } from '#lib/list-row.ts';
	import type { PageProps } from './$types';
	import { pageTitle } from '#lib/page-title.ts';
	import { pageEmptyTextClass } from '#lib/page-layout.ts';
	import FolderViewSwitch from '#lib/components/folder-view-switch.svelte';
	import { refreshAll } from '$app/navigation';
	import RowActionsMenu from '#lib/components/row-actions-menu.svelte';
	import { EntrySelection } from '#lib/entry-selection.svelte.ts';
	import { ShareOpsState } from '#lib/share-ops-state.svelte.ts';
	import {
		canAddTo,
		childSharePath,
		type ShareAction,
		type ShareDir,
		type ShareTarget
	} from '#lib/share-ops.ts';
	import ShareAddItems from '#lib/components/share-ops/share-add-items.svelte';
	import ShareDropArea from '#lib/components/share-ops/share-drop-area.svelte';
	import ShareOpsHost from '#lib/components/share-ops/share-ops-host.svelte';
	import ShareRowMenuItems from '#lib/components/share-ops/share-row-menu-items.svelte';
	import ShareSelectionActions from '#lib/components/share-ops/share-selection-actions.svelte';

	let { data }: PageProps = $props();

	// ページ内の絞り込み (→ docs/ui.md「一覧の絞り込み」)。一覧の部品が context から読む。
	const listFilter = provideListFilter();

	let browse = $derived(data.browse);
	let contentId = $derived(data.contentId);

	let breadcrumbs = $derived(pathCrumbs(browse.path));

	let currentName = $derived(breadcrumbs.at(-1)?.name ?? browse.folderTitle);

	let base = $derived(resolve('/folders/[id]', { id: String(contentId) }));

	// 並び順はパスを移動しても保つ (フォルダーの中を辿る操作であり、選び直す理由が無いため)。
	function browseHref(path: string): string {
		return browsePathHref(base, data.sort, path);
	}

	function sortHref(sort: BrowseSort): string {
		// 並び順を変えても、打った絞り込みは残す。階層を移るとき (browseHref) は、別の一覧なので引き継がない。
		return browsePathHref(base, sort, browse.path, listFilter.query);
	}

	let rows = $derived<FolderEntryRow[]>(
		browse.entries.map((entry) => ({
			source: { kind: 'content', id: contentId },
			path: childSharePath(browse.path, entry.name),
			entry,
			htmlPages: browse.htmlPages
		}))
	);

	// この場所が共有の中で操作できるなら、共有の画面と同じ操作を重ねる (→ docs/ui.md「共有の中の画面」)。
	let share = $derived(browse.share ?? null);
	let shareDir = $derived<ShareDir | null>(
		share === null
			? null
			: {
					shareId: share.id,
					shareName: share.name,
					path: share.path,
					access: share.access,
					trash: share.trash,
					uploadMaxBytes: share.uploadMaxBytes ?? null
				}
	);
	const selection = new EntrySelection(() => `${contentId}:${browse.path}`);
	const shareOps = new ShareOpsState(
		() => shareDir!,
		() => data.shares,
		() => refreshAll(),
		selection
	);
	// 中のフォルダーがホームに載っているかはこの画面の応答に無いので、「ホームに載せる」は共有の画面に任せる。
	const OMITTED_SHARE_ACTIONS: ShareAction[] = ['listOnHome'];

	function shareTarget(row: FolderEntryRow): ShareTarget | null {
		if (shareDir === null) return null;
		return {
			name: row.entry.name,
			path: childSharePath(shareDir.path, row.entry.name),
			isDir: row.entry.isDir,
			listed: false
		};
	}

	// macOS のディスクから届く名前は、濁点の付け方が送った名前と違うことがあるので、そろえて比べる。
	let listedNames = $derived(new Set(browse.entries.map((entry) => entry.name.normalize('NFC'))));

	function linksHref(row: FolderEntryRow): string {
		return linksFileHref(contentId, { path: row.path }, sortQuery(data.sort));
	}
</script>

{#snippet rowMenu(row: FolderEntryRow)}
	{const target = $derived(shareTarget(row))}
	{#if target !== null}
		<span class={rowMenuSlotClass()}>
			<RowActionsMenu name={row.entry.name}>
				<ShareRowMenuItems ops={shareOps} {target} omit={OMITTED_SHARE_ACTIONS} />
			</RowActionsMenu>
		</span>
	{/if}
{/snippet}

{#snippet selectionActions(rows: FolderEntryRow[], stacked: boolean)}
	<ShareSelectionActions
		ops={shareOps}
		targets={rows.map(shareTarget).filter((target) => target !== null)}
		{stacked}
	/>
{/snippet}

<svelte:head>
	<title>{pageTitle(currentName)}</title>
</svelte:head>

<div class="flex flex-1 flex-col py-6">
	<div class={browseGutterClass}>
		<!-- フォルダー直下でもパンくずを出す (トップと親グループへ戻る導線がここにしかないため)。 -->
		<BrowseBreadcrumb ancestors={browse.ancestors}>
			<BrowsePathCrumbs rootName={browse.folderTitle} path={browse.path} href={browseHref} />
		</BrowseBreadcrumb>

		<BrowseHeading
			heading={currentName}
			editHref={resolve('/contents/[id]', { id: String(data.contentId) })}
			visibility={browse.visibility}
			contentTitle={browse.folderTitle}
			canEdit={browse.canEdit}
			canAdd={shareDir !== null && canAddTo(shareDir.access)}
		>
			{#snippet addItems()}<ShareAddItems ops={shareOps} />{/snippet}
		</BrowseHeading>

		{#if browse.listView}
			<div class="mb-4"><FolderViewSwitch {contentId} current="folder" /></div>
		{/if}

		{#if browse.entries.length > 0}
			<BrowseControls>
				{#snippet sort()}
					<BrowseSortSelect value={data.sort} options={SORT_OPTIONS} href={sortHref} />
				{/snippet}
			</BrowseControls>
		{/if}
	</div>

	<ShareDropArea ops={shareOps} dir={shareDir}>
		{#if browse.entries.length === 0}
			<p class={pageEmptyTextClass}>{m.folder_browse_empty()}</p>
		{:else}
			<FolderEntryList
				count
				{rows}
				dirHref={(row) => browseHref(row.path)}
				{linksHref}
				trailing={shareDir !== null ? rowMenu : undefined}
				selection={shareDir !== null ? selection : undefined}
				{selectionActions}
			/>
		{/if}
	</ShareDropArea>
</div>

{#if shareDir !== null}
	<ShareOpsHost ops={shareOps} isListed={(name) => listedNames.has(name.normalize('NFC'))} />
{/if}
