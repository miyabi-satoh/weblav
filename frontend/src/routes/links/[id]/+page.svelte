<script lang="ts">
	import BrowseControls from '#lib/components/browse-controls.svelte';
	import BrowseHeading from '#lib/components/browse-heading.svelte';
	import { ListFilterState, provideListFilter } from '#lib/list-filter.svelte.ts';
	import { resolve } from '$app/paths';
	import { withQuery } from '#lib/href.ts';
	import * as m from '#lib/paraglide/messages.js';
	import { archiveItemDownloadHref, contentDownloadHref } from '#lib/api/urls.ts';
	import { breadcrumbLinkClass, pathCrumbs } from '#lib/breadcrumb.ts';
	import { RefreshedLinkPreviews } from '#lib/link-previews.svelte.ts';
	import BrowseBreadcrumb from '#lib/components/browse-breadcrumb.svelte';
	import LinksEntryList, { type LinksEntryRow } from '#lib/components/links-entry-list.svelte';
	import { browseGutterClass } from '#lib/list-row.ts';
	import type { PageProps } from './$types';
	import { pageTitle } from '#lib/page-title.ts';
	import { pageEmptyTextClass } from '#lib/page-layout.ts';

	// リンクの一覧のファイルを開いた画面 (→ docs/ui.md「リンクの一覧のファイル」)。
	// フォルダーの中・アーカイブのアイテム・ショートカットのどれも、この1つの画面で開く。
	let { data }: PageProps = $props();

	// ページ内の絞り込み (→ docs/ui.md「一覧の絞り込み」)。一覧の部品が context から読む。
	const listFilter = new ListFilterState();
	provideListFilter(listFilter);

	let contentId = $derived(data.contentId);
	let target = $derived(data.target);
	let linksFile = $derived(data.linksFile);

	// フォルダーの中なら、ファイルの手前のディレクトリをパンくずに並べる (フォルダーの画面と同じ形)。
	let folderCrumbs = $derived(pathCrumbs(target.path ?? '').slice(0, -1));

	function folderHref(path: string): string {
		return withQuery(resolve('/folders/[id]', { id: String(contentId) }), {
			...data.listQuery,
			...(path === '' ? {} : { path })
		});
	}

	let archiveHref = $derived(
		withQuery(resolve('/archives/[id]', { id: String(contentId) }), data.listQuery)
	);

	let downloadHref = $derived(
		target.item !== undefined
			? archiveItemDownloadHref(contentId, target.item)
			: contentDownloadHref(contentId, target.path)
	);

	let rows = $derived<LinksEntryRow[]>(
		(linksFile.links ?? []).map((link) => ({ contentId, target, ...link }))
	);

	// カードは覚えている情報ですぐ出し、サーバーに取り直しを頼んだ答えで差し替える (→ docs/ui.md「リンクのカード」)。
	const refreshed = new RefreshedLinkPreviews(() =>
		linksFile.links?.length ? { contentIds: [], linksFile: { contentId, ...target } } : undefined
	);
</script>

<svelte:head>
	<title>{pageTitle(linksFile.title)}</title>
</svelte:head>

<div class="py-6">
	<div class={browseGutterClass}>
		<BrowseBreadcrumb ancestors={linksFile.ancestors}>
			{#if linksFile.containerTitle != null}
				<span aria-hidden="true">/</span>
				{#if target.item !== undefined}
					<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- withQuery() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」) -->
					<a href={archiveHref} class={breadcrumbLinkClass}>{linksFile.containerTitle}</a>
				{:else}
					<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- withQuery() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」) -->
					<a href={folderHref('')} class={breadcrumbLinkClass}>{linksFile.containerTitle}</a>
					{#each folderCrumbs as crumb (crumb.path)}
						<span aria-hidden="true">/</span>
						<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- withQuery() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」) -->
						<a href={folderHref(crumb.path)} class={breadcrumbLinkClass}>{crumb.name}</a>
					{/each}
				{/if}
			{/if}
			<span aria-hidden="true">/</span>
			<span>{linksFile.name}</span>
		</BrowseBreadcrumb>

		<!-- 編集するのは、ファイルの入ったコンテンツ (ショートカットならそのもの)。 -->
		<BrowseHeading
			heading={linksFile.title}
			editHref={resolve('/contents/[id]', { id: String(contentId) })}
			visibility={linksFile.visibility}
			contentTitle={linksFile.containerTitle ?? linksFile.name}
			canEdit={linksFile.canEdit}
		/>

		{#if linksFile.links?.length}
			<BrowseControls />
		{/if}
	</div>

	{#if linksFile.links == null}
		<div class={['flex flex-col items-start gap-2', browseGutterClass]}>
			<p>{m.links_file_error()}</p>
			<!-- API への直リンク (→ #lib/api/urls.ts)。 -->
			<a
				href={downloadHref}
				class="text-primary underline underline-offset-4"
				target="_blank"
				rel="external noopener noreferrer"
			>
				{m.action_open_in_new_tab()}
			</a>
		</div>
	{:else if linksFile.links.length === 0}
		<p class={pageEmptyTextClass}>{m.links_file_empty()}</p>
	{:else}
		<LinksEntryList {rows} previewOf={(row) => refreshed.get(row.url) ?? row.preview} count />
	{/if}
</div>
