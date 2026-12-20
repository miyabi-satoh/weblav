<script lang="ts">
	import BrowseControls from '#lib/components/browse-controls.svelte';
	import BrowseHeading from '#lib/components/browse-heading.svelte';
	import ContentAddDialog from '#lib/components/content-add-dialog.svelte';
	import ContentAddItems from '#lib/components/content-add-items.svelte';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import { ListFilterState, provideListFilter } from '#lib/list-filter.svelte.ts';
	import { resolve } from '$app/paths';
	import * as m from '#lib/paraglide/messages.js';
	import { SORT_OPTIONS, browseSortHref, type BrowseSort } from '#lib/browse-sort.ts';
	import BrowseBreadcrumb from '#lib/components/browse-breadcrumb.svelte';
	import BrowseSortSelect from '#lib/components/browse-sort.svelte';
	import ContentList from '#lib/components/content-list.svelte';
	import type { PageProps } from './$types';
	import { pageTitle } from '#lib/page-title.ts';
	import { browseGutterClass } from '#lib/list-row.ts';
	import { pageEmptyTextClass } from '#lib/page-layout.ts';

	let { data }: PageProps = $props();

	// ページ内の絞り込み (→ docs/ui.md「一覧の絞り込み」)。一覧の部品が context から読む。
	const listFilter = new ListFilterState();
	provideListFilter(listFilter);

	let browse = $derived(data.browse);
	let addDialog = $state<ReturnType<typeof ContentAddDialog>>();

	function sortHref(sort: BrowseSort): string {
		// 並び順を変えても、打った絞り込みは残す。
		return browseSortHref(
			resolve('/groups/[id]', { id: String(data.contentId) }),
			sort,
			listFilter.query
		);
	}
</script>

<svelte:head><title>{pageTitle(browse.groupTitle)}</title></svelte:head>

{#snippet sortSelect()}
	<BrowseSortSelect value={data.sort} options={SORT_OPTIONS} href={sortHref} />
{/snippet}

<div class="py-6">
	<div class={browseGutterClass}>
		<!-- パンくずは常にURLナビゲーションで遷移する(folders/[id]/+page.svelteと同じ方針)。
		     ホーム -> 祖先group(ルートに近い順) -> 現在地(リンクなし)。 -->
		<BrowseBreadcrumb ancestors={browse.ancestors}>
			<span aria-hidden="true">/</span>
			<span>{browse.groupTitle}</span>
		</BrowseBreadcrumb>

		<BrowseHeading
			heading={browse.groupTitle}
			editHref={resolve('/contents/[id]', { id: String(data.contentId) })}
			visibility={browse.visibility}
			contentTitle={browse.groupTitle}
			canEdit={browse.canEdit}
			canAdd={browse.canAdd}
		>
			{#snippet addItems()}
				{#if browse.canEdit}<DropdownMenu.Separator />{/if}
				<!-- 「リンク...」などの種別の名前だけでは追加と分からないので、見出しを付ける。
				     見た目は DropdownMenu.Label に揃え、読み上げでも項目と結び付くよう GroupHeading にする。 -->
				<DropdownMenu.Group>
					<DropdownMenu.GroupHeading class="px-1.5 py-1 text-xs font-medium text-muted-foreground">
						{m.action_add_menu()}
					</DropdownMenu.GroupHeading>
					<ContentAddItems onSelect={(type) => addDialog?.openFor(type)} />
				</DropdownMenu.Group>
			{/snippet}
		</BrowseHeading>

		{#if browse.entries.length > 0}
			<BrowseControls sort={sortSelect} />
		{/if}
	</div>

	{#if browse.entries.length > 0}
		<ContentList entries={browse.entries} baseline={browse.visibility.effective} actions count />
	{:else}
		<p class={pageEmptyTextClass}>{m.group_browse_empty()}</p>
	{/if}
</div>

<ContentAddDialog bind:this={addDialog} parentId={data.contentId} />
