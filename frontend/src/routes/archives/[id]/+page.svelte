<script lang="ts">
	import FolderViewSwitch from '#lib/components/folder-view-switch.svelte';
	import BrowseHeading from '#lib/components/browse-heading.svelte';
	import { ListFilterState, provideListFilter } from '#lib/list-filter.svelte.ts';
	import { resolve } from '$app/paths';
	import * as m from '#lib/paraglide/messages.js';
	import { URL_WRITE_DELAY_MS } from '#lib/href.ts';
	import { linksFileHref } from '#lib/links-file.ts';
	import { browseGutterClass } from '#lib/list-row.ts';
	import BrowseBreadcrumb from '#lib/components/browse-breadcrumb.svelte';
	import ArchiveViewControls from '#lib/components/archive-view-controls.svelte';
	import ArchiveViewList, { type ArchiveViewRow } from '#lib/components/archive-view-list.svelte';
	import ArchiveStaleNotice from '#lib/components/archive-stale-notice.svelte';
	import ListFilterEmpty from '#lib/components/list-filter-empty.svelte';
	import type { PageProps, Snapshot } from './$types';
	import { pageTitle } from '#lib/page-title.ts';
	import { pageEmptyTextClass } from '#lib/page-layout.ts';
	import { client } from '#lib/api/client.ts';
	import type { components } from '#lib/api/schema.js';
	import { ArchivePagedList } from '#lib/archive-paged-list.svelte.ts';
	import {
		archiveListInit,
		viewChunks,
		viewRenew,
		viewShuffle
	} from '#lib/archive-list-request.ts';
	import { untrack } from 'svelte';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import ErrorDialog from '#lib/components/error-dialog.svelte';

	type ArchiveViewResponse = components['schemas']['ArchiveViewResponse'];
	type ArchiveViewItem = components['schemas']['ArchiveViewItem'];

	let { data }: PageProps = $props();

	// ページ内の絞り込み (→ docs/ui.md「一覧の絞り込み」)。語はサーバーで照らし (→ docs/archive.md「一覧の API を区切って返す」)、
	// 強調だけを一覧の部品が context から読んで出す。
	const listFilter = new ListFilterState();
	provideListFilter(listFilter);

	let contentId = $derived(data.contentId);

	/** 名前の語を打ち直した・一覧が古くなって取り直した結果。ページを移ったら (軸・並び順を選び直したら) 捨てる。 */
	// 編集ページのファイルのタブの `NameFilteredView` を使わないのは、結果が捨てられたときに、語で絞っていなくても見ていた行から取り直すため。
	// `NameFilteredView` は絞っていない間は読み込みの結果を出すので、取り直しが `refreshAll` になり、見ていた行へ戻れない。
	// `$state` だと中の `data` が包み直され、下の `refetched.data === data` が成り立たないので raw にする。
	let refetched = $state.raw<{ data: typeof data; view: ArchiveViewResponse } | null>(null);
	let view = $derived(refetched?.data === data ? refetched.view : data.view);

	let list = $derived(
		new ArchivePagedList<ArchiveViewItem>(
			view,
			viewChunks(data.contentId),
			viewShuffle(data.contentId),
			// 結果を作ったときの条件で取り直す。語を打ち直したときは、結果が替わってから一覧を作り直すので、語では作り直さない。
			untrack(() => viewRenew(data.contentId, data.filters, data.sort, appliedName))
		)
	);
	$effect(() => {
		const current = list;
		return () => current.dispose();
	});

	let listView = $state<ReturnType<typeof ArchiveViewList<ArchiveViewItem>> | undefined>();

	/** 今の軸・並び順・名前の語で、最初の区切りから取り直す。`keepPosition` なら、見ていた行へ戻る。 */
	async function refetch(nameFilter: string, keepPosition: boolean) {
		const position = keepPosition ? (listView?.firstVisibleIndex() ?? 0) : 0;
		const requestedFor = data;
		const requestInit = archiveListInit(contentId, data.filters, data.sort, nameFilter);
		// 取れなかったら理由を出す。黙ると、空の行が出たまま再読み込みのボタンも効かないように見えるため。
		const result = await errorDialog.attempt(() =>
			client.GET('/api/v1/contents/{id}/archive', requestInit)
		);
		const next = result?.data;
		// 待つ間にページを移った・別の語を打ったなら、古い結果を出さない。
		if (!next || requestedFor !== data || nameFilter !== appliedName) return;
		refetched = { data, view: next };
		if (position > 0) void listView?.scrollToIndex(position);
	}

	/** 一覧に効いている名前の語。打ち止めてから、URL に写すのと同じ間を置いて送る (→ docs/ui.md「一覧の絞り込み」)。 */
	let appliedName = $derived(data.nameFilter);
	$effect(() => {
		const typed = listFilter.value.trim();
		if (typed === appliedName.trim()) return;
		const timer = setTimeout(() => {
			appliedName = typed;
			void refetch(typed, false);
		}, URL_WRITE_DELAY_MS);
		return () => clearTimeout(timer);
	});

	// 結果が捨てられた (しばらく使わなかった) ら、見ていた所から取り直す。
	$effect(() => {
		if (list.expired) void refetch(appliedName, true);
	});

	function linksHref(row: ArchiveViewRow): string {
		return linksFileHref(contentId, { item: row.item.id }, data.filters);
	}

	const errorDialog = new ErrorDialogState();

	let nameActive = $derived(appliedName.trim() !== '');

	// 戻る・進むで来たときは、見ていた行から出す (→ docs/archive.md「画面が見える辺りを取りに行く」)。
	export const snapshot: Snapshot<number> = {
		capture: () => listView?.firstVisibleIndex() ?? 0,
		restore: (index) => {
			if (index > 0) void listView?.scrollToIndex(index);
		}
	};
</script>

<svelte:head>
	<title>{pageTitle(view.archiveTitle)}</title>
</svelte:head>

<div class="py-6">
	<div class={browseGutterClass}>
		<BrowseBreadcrumb ancestors={view.ancestors}>
			<span aria-hidden="true">/</span>
			<span>{view.archiveTitle}</span>
		</BrowseBreadcrumb>

		<BrowseHeading
			heading={view.archiveTitle}
			editHref={resolve('/contents/[id]', { id: String(contentId) })}
			visibility={view.visibility}
			contentTitle={view.archiveTitle}
			canEdit={view.canEdit}
		/>

		<div class="mb-4"><FolderViewSwitch {contentId} current="list" /></div>

		<ArchiveViewControls
			axes={view.axes}
			filters={data.filters}
			sort={data.sort}
			path={resolve('/archives/[id]', { id: String(contentId) })}
			total={nameActive ? view.totalAll : view.total}
			shown={nameActive ? view.total : undefined}
			hasItems={view.totalAll > 0}
			folderMissing={view.folderMissing}
		/>
		{#if list.stale}
			<ArchiveStaleNotice onreload={() => void refetch(appliedName, true)} />
		{/if}
	</div>

	{#if view.total === 0}
		{#if nameActive && view.totalAll > 0}
			<ListFilterEmpty />
		{:else}
			<p class={pageEmptyTextClass}>
				{view.folderMissing ? m.error_detail_archive_folder_missing() : m.archive_view_empty()}
			</p>
		{/if}
	{:else}
		<ArchiveViewList bind:this={listView} {list} archiveId={contentId} {linksHref} />
	{/if}
</div>

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
