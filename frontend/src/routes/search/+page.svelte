<script lang="ts">
	import LabeledInputBox from '#lib/components/labeled-input-box.svelte';
	import { onMount, untrack } from 'svelte';
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import FolderIcon from '@lucide/svelte/icons/folder';
	import HardDriveIcon from '@lucide/svelte/icons/hard-drive';
	import HouseIcon from '@lucide/svelte/icons/house';
	import { contentTypeIcon } from '#lib/content-types.ts';
	import { withQuery } from '#lib/href.ts';
	import { linksFileHref, LinksFileIcon } from '#lib/links-file.ts';
	import {
		scopeStart,
		type RowLocation,
		type RowLocationLevel,
		type ScopePlace
	} from '#lib/row-location.ts';
	import * as m from '#lib/paraglide/messages.js';
	import * as ToggleGroup from '#lib/components/ui/toggle-group/index.ts';
	import BrowseLayoutToggle from '#lib/components/browse-layout-toggle.svelte';
	import ContentList from '#lib/components/content-list.svelte';
	import FolderEntryList, { type FolderEntryRow } from '#lib/components/folder-entry-list.svelte';
	import LinksEntryList, { type LinksEntryRow } from '#lib/components/links-entry-list.svelte';
	import type { components } from '#lib/api/schema.js';
	import { browseGutterClass, browseToggleItemClass } from '#lib/list-row.ts';
	import { pageEmptyTextClass, pageHeadingClass } from '#lib/page-layout.ts';
	import { pageTitle } from '#lib/page-title.ts';
	import { searchHref, searchScopeLevels } from '#lib/search-scope.ts';
	import { formatNumber } from '#lib/format.ts';
	import type { PageProps } from './$types';

	type ContentEntry = components['schemas']['ContentResponse'];
	type GroupAncestor = components['schemas']['GroupAncestor'];

	// 範囲の名前は、幅が足りなければフォルダーの名前だけを切り詰める。訳の語順を崩さないよう、
	// 文言を目印で組んでから、名前の前と後ろに分ける。
	const SCOPE_TITLE_MARK = '\u0000';
	let scopeLabelParts = $derived(
		m.search_scope_within({ title: SCOPE_TITLE_MARK }).split(SCOPE_TITLE_MARK)
	);

	/** 打ち止めてから探すまでの間。1文字ごとに問い合わせず、打っている間に結果が揺れないようにする。 */
	const SEARCH_DELAY_MS = 300;
	/** 打ち止め待ちの検索。範囲を切り替えたら取り消す。残すと、切り替える前の範囲で URL を上書きするため。 */
	let pendingSearch: ReturnType<typeof setTimeout> | undefined;

	let { data }: PageProps = $props();

	// 開いたときの語。以後は入力欄が持ち、URL はそれを追いかける。
	let query = $state(page.url.searchParams.get('q') ?? '');
	let input = $state<HTMLInputElement | null>(null);
	/** 最後に URL へ送った語。これと違う `q` が届いたら、入力欄の外 (ヘッダーの虫眼鏡など) で変わったもの。 */
	let sent = (page.url.searchParams.get('q') ?? '').trim();

	// 結果から戻ったときにキーボードを開いて結果を覆わないよう、語が空のときだけ欄にフォーカスを入れる。
	onMount(() => {
		if (query === '') input?.focus();
	});

	$effect.pre(() => {
		const q = data.q;
		untrack(() => {
			if (q.trim() === sent) return;
			query = q;
			sent = q.trim();
		});
	});

	// 履歴は置き換えにして、打つたびに戻るの段を増やさない。戻ると、検索を開く前の画面へ戻る。
	function search(q: string) {
		sent = q;
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- searchHref() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」)
		void goto(searchHref(q, data.scope, data.all), {
			replace: true,
			reset: false
		});
	}

	/** 範囲の切り替え。語はまだ URL に送っていない打ちかけの分も含めて、そのまま探し直す。 */
	function switchScope(all: boolean) {
		const q = query.trim();
		sent = q;
		clearTimeout(pendingSearch);
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- searchHref() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」)
		void goto(searchHref(q, data.scope, all), {
			replace: true,
			reset: false
		});
	}

	$effect(() => {
		const next = query.trim();
		if (next === data.q.trim()) return;
		pendingSearch = setTimeout(() => search(next), SEARCH_DELAY_MS);
		return () => clearTimeout(pendingSearch);
	});

	function handleSubmit(event: SubmitEvent) {
		event.preventDefault();
		const next = query.trim();
		if (next !== data.q.trim()) search(next);
	}

	let result = $derived(data.result);
	let contentHits = $derived(result?.contents ?? []);
	let fileHits = $derived(result?.files ?? []);
	let linkHits = $derived(result?.links ?? []);
	let shareHits = $derived(result?.shares ?? []);
	let hasHits = $derived(
		contentHits.length + fileHits.length + shareHits.length + linkHits.length > 0
	);

	// 2段目に出す、どこにあるか。上のグループから順に並べ、押すと選んだ段の画面を開く (→ docs/search.md「画面」)。

	/** 範囲にしている場所。その中を探している間は、範囲より上はどの行も同じなので、行には範囲から下だけを出す。 */
	let scopePlace = $derived<ScopePlace | null>(
		data.scope && 'within' in data.scope && !data.all
			? { contentId: Number(data.scope.within), depth: scopeDepth(data.scope.path) }
			: null
	);
	/** 共有の中を範囲にしているときの、その共有の id と階層の深さ。 */
	let shareScope = $derived(
		data.scope && 'share' in data.scope && !data.all
			? { shareId: Number(data.scope.share), depth: scopeDepth(data.scope.path) }
			: null
	);

	function scopeDepth(path: string | undefined): number {
		return path ? path.split('/').length : 0;
	}

	/**
	 * 当たりの場所。`ancestors` は上のグループ、`own` は当たりを持つコンテンツ (`ownId`) から下の段。
	 * どちらも無ければ (ルート直下のコンテンツ)「ホーム」。
	 */
	function locationOf(
		ancestors: GroupAncestor[],
		own: RowLocationLevel[] = [],
		ownId?: number
	): RowLocation {
		const levels: RowLocationLevel[] = [
			...ancestors.map((group) => ({
				label: group.title,
				href: resolve('/groups/[id]', { id: String(group.id) }),
				icon: contentTypeIcon('group')
			})),
			...own
		];
		if (levels.length === 0) {
			return { levels: [{ label: m.breadcrumb_home(), href: resolve('/'), icon: HouseIcon }] };
		}
		const from = scopeStart(
			scopePlace,
			ancestors.map((group) => group.id),
			ownId
		);
		return from === undefined ? { levels } : { levels, from };
	}

	function archiveLevel(id: number, title: string): RowLocationLevel {
		return {
			label: title,
			href: resolve('/archives/[id]', { id: String(id) }),
			icon: contentTypeIcon('folder')
		};
	}

	/**
	 * `top` (フォルダー・共有) と、その中の `path` にあるものまでの階層。`path` は、そのもの自身の名前まで含む。
	 * `hrefFor` は、中のフォルダー (`top` からの相対パス) への href。
	 */
	function pathLevels(
		top: RowLocationLevel,
		path: string,
		hrefFor: (dirPath: string) => string
	): RowLocationLevel[] {
		const dirs = path.split('/').slice(0, -1);
		return [
			top,
			...dirs.map((label, index) => ({
				label,
				href: hrefFor(dirs.slice(0, index + 1).join('/')),
				icon: FolderIcon
			}))
		];
	}

	function folderLevels(id: number, title: string, path: string): RowLocationLevel[] {
		const href = resolve('/folders/[id]', { id: String(id) });
		return pathLevels({ label: title, href, icon: contentTypeIcon('folder') }, path, (dirPath) =>
			withQuery(href, { path: dirPath })
		);
	}

	let placements = $derived(new Map(contentHits.map((hit) => [hit.content.id, hit])));

	function contentLocation(content: ContentEntry): RowLocation {
		return locationOf(placements.get(content.id)?.ancestors ?? []);
	}

	/** 説明だけで当たったものは、何で当たったか分かるよう説明を添える。 */
	function contentSubtitle(content: ContentEntry): string | null {
		const hit = placements.get(content.id);
		return hit?.matchedInDescription && content.description ? content.description : null;
	}

	let fileRows = $derived<FolderEntryRow[]>(
		fileHits.map((hit) => ({
			source: { kind: 'content', id: hit.contentId },
			path: hit.path,
			entry: hit.entry,
			listed: hit.listed,
			// 一覧の表示の索引で当たった行は、閲覧の画面と同じく階層を見せず、一覧の表示を場所にする (→ docs/search.md「画面」)。
			location: locationOf(
				hit.ancestors,
				hit.listed
					? [archiveLevel(hit.contentId, hit.folderTitle)]
					: folderLevels(hit.contentId, hit.folderTitle, hit.path),
				hit.contentId
			)
		}))
	);

	function folderHref(row: FolderEntryRow): string {
		return withQuery(resolve('/folders/[id]', { id: String(row.source.id) }), { path: row.path });
	}

	function shareHref(shareId: number, path: string): string {
		const href = resolve('/shares/[id]', { id: String(shareId) });
		return path === '' ? href : withQuery(href, { path });
	}

	/** 共有の中の行。場所は共有と、その中の階層。共有の中を範囲にしているときは、範囲から下だけを出す。 */
	let shareRows = $derived<FolderEntryRow[]>(
		shareHits.map((hit) => {
			const levels = pathLevels(
				{ label: hit.shareName, href: shareHref(hit.shareId, ''), icon: HardDriveIcon },
				hit.path,
				(dirPath) => shareHref(hit.shareId, dirPath)
			);
			return {
				source: { kind: 'share', id: hit.shareId },
				path: hit.path,
				entry: hit.entry,
				location:
					shareScope?.shareId === hit.shareId ? { levels, from: shareScope.depth } : { levels }
			};
		})
	);

	function shareDirHref(row: FolderEntryRow): string {
		return shareHref(row.source.id, row.path);
	}

	/** フォルダーの中の行 (番号で始まる) と重ならないよう、頭に `share/` を付ける。 */
	function sharePreviewKey(row: FolderEntryRow): string {
		return `share/${row.source.id}/${row.path}`;
	}

	/**
	 * URL の `preview` に持つ、ファイルの行の見分け (→ #lib/preview-url.svelte.ts)。いくつものフォルダーの行が並ぶので、
	 * フォルダーの番号を前に付ける。`/` を含むので、コンテンツの行 (番号) とも重ならない。
	 */
	function filePreviewKey(row: FolderEntryRow): string {
		return `${row.source.id}/${row.path}`;
	}

	function folderLinksHref(row: FolderEntryRow): string {
		return linksFileHref(row.source.id, { path: row.path });
	}

	/** リンクの一覧の中の行。どの一覧にあるかと、`note` で当たったときは `note` を2段目に出す。 */
	let linkRows = $derived<LinksEntryRow[]>(
		linkHits.map((hit) => {
			const target = {
				...(hit.path != null ? { path: hit.path } : {}),
				...(hit.item != null ? { item: hit.item } : {})
			};
			// 一覧のファイルを入れているフォルダーの階層かアーカイブ。ショートカットの一覧には無い。
			const container =
				hit.containerTitle == null
					? []
					: hit.path != null
						? folderLevels(hit.contentId, hit.containerTitle, hit.path)
						: [archiveLevel(hit.contentId, hit.containerTitle)];
			const file = {
				label: hit.fileTitle,
				href: linksFileHref(hit.contentId, target),
				icon: LinksFileIcon
			};
			return {
				contentId: hit.contentId,
				target,
				url: hit.url,
				note: hit.note,
				preview: hit.preview,
				subtitle: hit.matchedInNote && hit.note ? hit.note : null,
				location: locationOf(
					hit.ancestors,
					[...container, file],
					hit.containerTitle == null ? undefined : hit.contentId
				)
			};
		})
	);
</script>

<svelte:head><title>{pageTitle(m.search_title())}</title></svelte:head>

{#snippet sectionHeading(title: string, count: number, truncated: boolean)}
	<h2 class={['mb-2 flex items-baseline gap-2', browseGutterClass]}>
		<span class="text-base font-semibold">{title}</span>
		<span class="text-sm text-muted-foreground">
			{truncated
				? m.search_section_count_truncated({ count: formatNumber(count) })
				: m.search_section_count({ count: formatNumber(count) })}
		</span>
	</h2>
{/snippet}

{#snippet truncatedNote(count: number)}
	<p class={['mt-2', pageEmptyTextClass]}>
		{m.search_truncated({ count: formatNumber(count) })}
	</p>
{/snippet}

{#snippet incompleteNotes(margin: string)}
	{#if result?.foldersIncomplete}
		<p class={[margin, pageEmptyTextClass]}>{m.search_folders_incomplete()}</p>
	{/if}
	{#if result?.sharesIncomplete}
		<p class={[result.foldersIncomplete ? 'mt-2' : margin, pageEmptyTextClass]}>
			{m.search_shares_incomplete()}
		</p>
	{/if}
{/snippet}

<div class="py-6">
	<!-- 結果との間は、一覧の上の段と一覧の間と同じにする。 -->
	<div class={[browseGutterClass, hasHits && 'mb-4']}>
		<h1 class={pageHeadingClass}>{m.search_title()}</h1>

		<!-- 一覧の上の段と同じく、語の欄を伸ばし、リストとタイルの切り替えを1段目の右端に置く (→ docs/ui.md「UI 全般」)。 -->
		<div class="flex items-start gap-2.5">
			<form role="search" class="min-w-0 flex-1" onsubmit={handleSubmit}>
				<LabeledInputBox
					id="search-query"
					label={m.search_query_label()}
					clearLabel={m.search_query_clear_button()}
					bind:input
					bind:value={query}
				/>
			</form>
			{#if hasHits}
				<BrowseLayoutToggle />
			{/if}
		</div>

		{#if data.scopeTitle !== null}
			<div class="mt-2.5 flex">
				<!-- 閲覧ページから開いたときだけ出す。最初はそのページの中を選んでおく (→ docs/search.md「範囲」)。 -->
				<ToggleGroup.Root
					type="single"
					variant="outline"
					class="min-w-0"
					aria-label={m.search_scope_label()}
					bind:value={
						() => (data.all ? 'all' : 'within'),
						// 選んでいる側をもう一度押すと選択が外れる (空の値が来る) が、どちらかは常に選んでおく。
						(next) => {
							if (next === 'within' || next === 'all') switchScope(next === 'all');
						}
					}
				>
					<!-- 部品の既定の shrink-0 を外し、幅が足りなければこちらを縮める。 -->
					<ToggleGroup.Item value="within" class={['min-w-0 shrink px-4', browseToggleItemClass]}>
						{@const [before, after] = scopeLabelParts}
						{@const levels = searchScopeLevels(data.scope?.path)}
						<!-- 幅が足りなければフォルダーの名前 (頭の1字は残す) だけを縮める。階層は見分けるのに要るので縮めず、 -->
						<!-- スマートフォンの幅では、切り替えが1段に収まるよう上限を決めて、超えた分だけを切り詰める。 -->
						<span class="flex min-w-0">
							<span class="shrink-0">{before}</span>
							<span class="min-w-7 truncate">{data.scopeTitle}</span>
							<!-- 先頭の空白 (` / 2025`) が flex の項目の端で詰められないよう、空白をそのまま残す。 -->
							<span
								class="max-w-16 shrink-0 overflow-hidden text-ellipsis whitespace-pre sm:max-w-none"
							>
								{levels.upper}
							</span>
							<span
								class="max-w-24 shrink-0 overflow-hidden text-ellipsis whitespace-pre sm:max-w-none"
							>
								{levels.last}
							</span>
							<span class="shrink-0">{after}</span>
						</span>
					</ToggleGroup.Item>
					<ToggleGroup.Item value="all" class={['shrink-0 px-4', browseToggleItemClass]}>
						{m.search_scope_all()}
					</ToggleGroup.Item>
				</ToggleGroup.Root>
			</div>
		{/if}
	</div>

	{#if data.failed}
		<p class={['mt-6', pageEmptyTextClass]}>{m.search_fetch_failed()}</p>
	{:else if result && !hasHits}
		<p class={['mt-6', pageEmptyTextClass]}>{m.common_no_matches({ query: data.q.trim() })}</p>
		{@render incompleteNotes('mt-2')}
	{:else if result}
		{#if contentHits.length > 0}
			<section>
				{@render sectionHeading(
					m.search_contents_heading(),
					contentHits.length,
					result.contentsTruncated
				)}
				<ContentList
					entries={contentHits.map((hit) => hit.content)}
					subtitle={contentSubtitle}
					location={contentLocation}
				/>
				{#if result.contentsTruncated}
					{@render truncatedNote(contentHits.length)}
				{/if}
			</section>
		{/if}
		{#if fileRows.length > 0}
			<section class={contentHits.length > 0 ? 'mt-8' : undefined}>
				{@render sectionHeading(m.search_files_heading(), fileRows.length, result.filesTruncated)}
				<FolderEntryList
					rows={fileRows}
					dirHref={folderHref}
					linksHref={folderLinksHref}
					previewKey={filePreviewKey}
				/>
				{#if result.filesTruncated}
					{@render truncatedNote(fileRows.length)}
				{/if}
			</section>
		{/if}
		{#if shareRows.length > 0}
			<section class={contentHits.length + fileRows.length > 0 ? 'mt-8' : undefined}>
				{@render sectionHeading(
					m.search_shares_heading(),
					shareRows.length,
					result.sharesTruncated
				)}
				<!-- 共有の中のリンクの一覧のファイルは、ほかのテキストと同じくビューアーで開く (→ docs/shares.md「口の一覧」)。 -->
				<FolderEntryList
					rows={shareRows}
					dirHref={shareDirHref}
					linksHref={() => undefined}
					previewKey={sharePreviewKey}
				/>
				{#if result.sharesTruncated}
					{@render truncatedNote(shareRows.length)}
				{/if}
			</section>
		{/if}
		{#if linkRows.length > 0}
			<section
				class={contentHits.length + fileRows.length + shareRows.length > 0 ? 'mt-8' : undefined}
			>
				{@render sectionHeading(m.search_links_heading(), linkRows.length, result.linksTruncated)}
				<LinksEntryList rows={linkRows} />
				{#if result.linksTruncated}
					{@render truncatedNote(linkRows.length)}
				{/if}
			</section>
		{/if}
		{@render incompleteNotes('mt-8')}
	{/if}
</div>
