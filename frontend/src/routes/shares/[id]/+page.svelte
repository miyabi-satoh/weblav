<script lang="ts">
	import { refreshAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { isAdmin } from '#lib/auth.ts';
	import * as m from '#lib/paraglide/messages.js';
	import { breadcrumbLinkClass, pathCrumbs } from '#lib/breadcrumb.ts';
	import { SORT_OPTIONS, browsePathHref, type BrowseSort } from '#lib/browse-sort.ts';
	import { LOCATION_SEPARATOR } from '#lib/root-location.ts';
	import { ListFilterState, provideListFilter } from '#lib/list-filter.svelte.ts';
	import { browseGutterClass, rowMenuSlotClass } from '#lib/list-row.ts';
	import { mutedLinkClass, pageEmptyTextClass } from '#lib/page-layout.ts';
	import { pageTitle } from '#lib/page-title.ts';
	import { EntrySelection } from '#lib/entry-selection.svelte.ts';
	import { ShareOpsState } from '#lib/share-ops-state.svelte.ts';
	import {
		canAddTo,
		childSharePath,
		shareEntryHref,
		shareRowActions,
		type ShareDir
	} from '#lib/share-ops.ts';
	import BrowseBreadcrumb from '#lib/components/browse-breadcrumb.svelte';
	import BrowsePathCrumbs from '#lib/components/browse-path-crumbs.svelte';
	import BrowseHeading from '#lib/components/browse-heading.svelte';
	import BrowseControls from '#lib/components/browse-controls.svelte';
	import BrowseSortSelect from '#lib/components/browse-sort.svelte';
	import FolderEntryList, { type FolderEntryRow } from '#lib/components/folder-entry-list.svelte';
	import RowActionsMenu from '#lib/components/row-actions-menu.svelte';
	import ShareAddItems from '#lib/components/share-ops/share-add-items.svelte';
	import ShareOpsHost from '#lib/components/share-ops/share-ops-host.svelte';
	import ShareRowMenuItems from '#lib/components/share-ops/share-row-menu-items.svelte';
	import ShareSelectionActions from '#lib/components/share-ops/share-selection-actions.svelte';
	import type { PageProps } from './$types';

	// 共有の中の画面 (→ docs/ui.md「共有の中の画面」)。フォルダーのコンテンツの画面と同じ一覧に、
	// その人に許された操作 (追加・⋮) を重ねる。
	let { data }: PageProps = $props();

	const listFilter = new ListFilterState();
	provideListFilter(listFilter);

	let browse = $derived(data.browse);
	let shareId = $derived(data.shareId);
	let crumbs = $derived(pathCrumbs(browse.path));
	let currentName = $derived(crumbs.at(-1)?.name ?? browse.share.name);

	let dir = $derived<ShareDir>({
		shareId,
		shareName: browse.share.name,
		path: browse.path,
		access: browse.access,
		trash: browse.trash,
		uploadMaxBytes: browse.uploadMaxBytes ?? null
	});
	const selection = new EntrySelection(() => `${shareId}:${browse.path}`);
	const ops = new ShareOpsState(
		() => dir,
		() => data.shares,
		() => refreshAll(),
		selection
	);

	// 並び順は階層を移っても保つ (フォルダーの画面と同じ)。
	function browseHref(path: string): string {
		return browsePathHref(resolve('/shares/[id]', { id: String(shareId) }), data.sort, path);
	}

	function sortHref(sort: BrowseSort): string {
		return browsePathHref(
			resolve('/shares/[id]', { id: String(shareId) }),
			sort,
			browse.path,
			listFilter.query
		);
	}

	type ShareEntry = (typeof browse.entries)[number];

	/** シンボリックリンクの行に添えるもの。先を含む共有の画面を開き、ファイルなら、その中でビューアーも開く。 */
	function symlinkOf({ isDir, link }: ShareEntry): FolderEntryRow['symlink'] {
		if (!link) return undefined;
		// 行き先が無いときの「シンボリックリンク」は、`badge` で出す。
		if (!link.target) return { text: m.shares_symlink_closed() };
		const { shareId: id, shareName, path } = link.target;
		return {
			href: shareEntryHref(resolve('/shares/[id]', { id: String(id) }), data.sort, path, isDir),
			text: `${m.shares_symlink_badge()} → ${[shareName, ...path.split('/')].filter((part) => part !== '').join(LOCATION_SEPARATOR)}`
		};
	}

	function badgeOf({ link, listedAs }: ShareEntry): string | undefined {
		if (link) return link.target ? undefined : m.shares_symlink_badge();
		return listedAs ? m.shares_listed_badge() : undefined;
	}

	let rows = $derived<FolderEntryRow[]>(
		browse.entries.map((entry) => ({
			source: { kind: 'share', id: shareId },
			path: childSharePath(browse.path, entry.name),
			entry,
			badge: badgeOf(entry),
			symlink: symlinkOf(entry)
		}))
	);
	let listedByPath = $derived(
		new Map(
			browse.entries.map((entry) => [childSharePath(browse.path, entry.name), entry.listedAs])
		)
	);

	function targetOf(row: FolderEntryRow) {
		return {
			name: row.entry.name,
			path: row.path,
			isDir: row.entry.isDir,
			listed: listedByPath.get(row.path) != null
		};
	}

	function hasActions(row: FolderEntryRow): boolean {
		return shareRowActions(browse.access, targetOf(row), ops.copyDestinationExists).length > 0;
	}
</script>

{#snippet rowMenu(row: FolderEntryRow)}
	{#if hasActions(row)}
		<span class={rowMenuSlotClass()}>
			<RowActionsMenu name={row.entry.name}>
				<ShareRowMenuItems {ops} target={targetOf(row)} />
			</RowActionsMenu>
		</span>
	{/if}
{/snippet}

{#snippet selectionActions(rows: FolderEntryRow[], stacked: boolean)}
	<ShareSelectionActions {ops} targets={rows.map(targetOf)} {stacked} />
{/snippet}

<svelte:head>
	<title>{pageTitle(currentName)}</title>
</svelte:head>

<div class="py-6">
	<div class={browseGutterClass}>
		<!-- ホーム / 共有 / 共有の名前 / … (→ docs/ui.md「共有の中の画面」)。 -->
		<BrowseBreadcrumb ancestors={[]}>
			<span aria-hidden="true">/</span>
			<a href={resolve('shares')} class={breadcrumbLinkClass}>{m.shares_heading()}</a>
			<BrowsePathCrumbs rootName={browse.share.name} path={browse.path} href={browseHref} />
		</BrowseBreadcrumb>

		<div class="mb-4 flex flex-col gap-1">
			<BrowseHeading
				class=""
				heading={currentName}
				contentTitle={browse.share.name}
				canEdit={isAdmin(page.data.user)}
				canAdd={canAddTo(browse.access)}
				editHref={resolve('/admin/roots/[id]', { id: String(browse.share.id) })}
			>
				{#snippet addItems()}<ShareAddItems {ops} />{/snippet}
			</BrowseHeading>
			<!-- ここを載せたコンテンツがあれば、ホームで何という名前で見えているかを出し、そのコンテンツへつなぐ。 -->
			{#if browse.listedAs}
				<a
					href={resolve('/folders/[id]', { id: String(browse.listedAs.contentId) })}
					class={[mutedLinkClass, 'self-start']}
				>
					{m.shares_listed_heading({ title: browse.listedAs.title })}
				</a>
			{/if}
		</div>

		{#if browse.entries.length > 0}
			<BrowseControls>
				{#snippet sort()}
					<BrowseSortSelect value={data.sort} options={SORT_OPTIONS} href={sortHref} />
				{/snippet}
			</BrowseControls>
		{/if}
	</div>

	{#if browse.entries.length === 0}
		<p class={pageEmptyTextClass}>{m.folder_browse_empty()}</p>
	{:else}
		<FolderEntryList
			count
			{rows}
			dirHref={(row) => browseHref(row.path)}
			linksHref={() => undefined}
			trailing={rowMenu}
			{selection}
			{selectionActions}
		/>
	{/if}
</div>

<ShareOpsHost {ops} />
