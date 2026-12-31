<script lang="ts">
	import WithTooltip from '#lib/components/with-tooltip.svelte';
	import LabeledInputBox from '#lib/components/labeled-input-box.svelte';
	import { onMount, untrack } from 'svelte';
	import { goto, refreshAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import FolderIcon from '@lucide/svelte/icons/folder';
	import HardDriveIcon from '@lucide/svelte/icons/hard-drive';
	import HouseIcon from '@lucide/svelte/icons/house';
	import { contentTypeIcon, folderView } from '#lib/content-types.ts';
	import { pathCrumbs } from '#lib/breadcrumb.ts';
	import { withQuery } from '#lib/href.ts';
	import { parentPath, pathSegments } from '#lib/relative-path.ts';
	import { linksFileHref, LinksFileIcon } from '#lib/links-file.ts';
	import {
		scopeStart,
		type RowLocation,
		type RowLocationLevel,
		type ScopePlace
	} from '#lib/row-location.ts';
	import * as m from '#lib/paraglide/messages.js';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import { Button, buttonVariants } from '#lib/components/ui/button/index.ts';
	import PlusIcon from '@lucide/svelte/icons/plus';
	import XIcon from '@lucide/svelte/icons/x';
	import { client } from '#lib/api/client.ts';
	import { fetchOrNull } from '#lib/api/load.ts';
	import { isLinksFileName } from '#lib/file-kind.ts';
	import { Spinner } from '#lib/components/ui/spinner/index.ts';
	import BrowseLayoutToggle from '#lib/components/browse-layout-toggle.svelte';
	import ContentList from '#lib/components/content-list.svelte';
	import FolderEntryList, { type FolderEntryRow } from '#lib/components/folder-entry-list.svelte';
	import LinksEntryList, { type LinksEntryRow } from '#lib/components/links-entry-list.svelte';
	import type { components } from '#lib/api/schema.js';
	import { browseGutterClass } from '#lib/list-row.ts';
	import { pageEmptyTextClass, pageHeadingClass, sectionHeadingClass } from '#lib/page-layout.ts';
	import { pageTitle } from '#lib/page-title.ts';
	import {
		encodeSearchScope,
		hasSearchHits,
		searchHref,
		searchScopeLevels,
		type SearchScope
	} from '#lib/search-scope.ts';
	import { formatNumber } from '#lib/format.ts';
	import type { PageProps } from './$types';

	type ContentEntry = components['schemas']['ContentResponse'];
	type GroupAncestor = components['schemas']['GroupAncestor'];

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

	/**
	 * 選んでいる範囲。結果 (`data`) が届く前に続けて外したときに、前に外した場所が戻らないよう、届くまでは押した結果を持つ。
	 */
	let selectedScopes = $derived(data.scopes);

	// 履歴は置き換えにして、打つたびに戻るの段を増やさない。戻ると、検索を開く前の画面へ戻る。
	function search(q: string, scopes = selectedScopes) {
		sent = q;
		selectedScopes = scopes;
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- searchHref() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」)
		void goto(searchHref(q, scopes, data.from), { replace: true, reset: false });
	}

	/** 範囲の場所を足す・外す。語はまだ URL に送っていない打ちかけの分も含めて、そのまま探し直す。 */
	function switchScope(scopes: SearchScope[]) {
		clearTimeout(pendingSearch);
		search(query.trim(), scopes);
	}

	// 「＋ 場所」の一覧に出す場所。並ぶのはホームの1段目と共有だけで数が限られるので、開くたびに取り直す
	// (→ docs/search.md「範囲」)。
	let menuOpen = $state(false);
	let loadingPlaces = $state(false);
	let homePlaces = $state<ContentEntry[]>([]);
	let sharePlaces = $state<components['schemas']['ShareResponse'][]>([]);
	/** 検索を開く前にいた場所 (`from`) の題。その場所のチップを外したときだけ一覧に出す。 */
	let fromTitle = $state<string | null>(null);
	function hasScope(scope: SearchScope): boolean {
		return selectedScopes.some((item) => encodeSearchScope(item) === encodeSearchScope(scope));
	}
	/** 範囲の場所のチップ。名前は結果と一緒に届くので、結果にある場所のうち、まだ選んでいるものを出す。 */
	let scopeChips = $derived(
		data.scopes.flatMap((scope, index) =>
			hasScope(scope) ? [{ scope, title: data.scopeTitles[index] ?? '' }] : []
		)
	);
	async function loadPlaces() {
		loadingPlaces = true;
		const from = data.from;
		const [contents, shares, origin] = await Promise.all([
			fetchOrNull(client.GET('/api/v1/contents')),
			data.user ? fetchOrNull(client.GET('/api/v1/shares')) : null,
			from && !hasScope(from)
				? fetchOrNull(
						client.GET('/api/v1/search', {
							params: { query: { q: '', scope: [encodeSearchScope(from)] } }
						})
					)
				: null
		]);
		// ホームと同じ順 (並び順の既定) で、中を探せるものだけ。
		homePlaces = (contents ?? []).filter(
			(item) =>
				item.type === 'group' ||
				item.type === 'folder' ||
				(item.type === 'file' && isLinksFileName(item.fileName))
		);
		sharePlaces = shares ?? [];
		fromTitle = origin?.scopeTitles[0] ?? null;
		loadingPlaces = false;
	}
	/** ホームに並ぶコンテンツの項目の絵柄。並ぶファイルはリンクの一覧だけ (→ `loadPlaces`)。 */
	function homePlaceIcon(item: ContentEntry): typeof FolderIcon {
		if (item.type === 'file') return LinksFileIcon;
		return contentTypeIcon(item.type, item.type === 'folder' ? folderView(item) : 'folder');
	}
	/**
	 * 開いていた場所の項目の絵柄。ホーム・共有の区画の項目と同じ絵柄にする。
	 * ホームに並ばないコンテンツ (グループの中のもの) は種類が分からないので `undefined` (絵柄の幅だけ空ける)。
	 */
	function openedIcon(scope: SearchScope): typeof FolderIcon | undefined {
		if (scope.path !== '') return FolderIcon;
		if (scope.kind === 'share') return HardDriveIcon;
		const item = homePlaces.find((place) => String(place.id) === scope.id);
		return item && homePlaceIcon(item);
	}
	function addScope(scope: SearchScope) {
		switchScope([...selectedScopes, scope]);
	}
	/** チップの名前。フォルダーの中の階層は、最後の2段までを付ける。 */
	function titleWithPath(title: string, path: string): string {
		const levels = searchScopeLevels(path);
		return title + levels.upper + levels.last;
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
		// 同じ語での移動は読み込み直しにならないので、失敗した検索はここで取り直す。
		else if (data.failed) void refreshAll();
	}

	let result = $derived(data.result);
	let contentHits = $derived(result?.contents ?? []);
	let fileHits = $derived(result?.files ?? []);
	let linkHits = $derived(result?.links ?? []);
	let shareHits = $derived(result?.shares ?? []);
	let hasHits = $derived(result !== null && hasSearchHits(result));
	/** 探していない所があることの断り。 */
	let incompleteNotes = $derived(
		[
			result?.foldersIncomplete && m.search_folders_incomplete(),
			result?.sharesIncomplete && m.search_shares_incomplete(),
			result?.foldersUnreachable && m.search_folders_unreachable(),
			result?.sharesUnreachable && m.search_shares_unreachable()
		].filter((note) => typeof note === 'string')
	);

	// 2段目に出す、どこにあるか。上のグループから順に並べ、押すと選んだ段の画面を開く (→ docs/search.md「画面」)。

	/** 範囲にしている場所。その中を探している間は、範囲より上はどの行も同じなので、行には範囲から下だけを出す。 */
	let scopePlaces = $derived<ScopePlace[]>(
		data.scopes
			.filter((scope) => scope.kind === 'content')
			.map((scope) => ({
				contentId: Number(scope.id),
				depth: pathSegments(scope.path).length,
				path: scope.path
			}))
	);
	let shareScopes = $derived(data.scopes.filter((scope) => scope.kind === 'share'));

	/**
	 * 当たりの場所。`ancestors` は上のグループ、`own` は当たりを持つコンテンツ (`ownId`) から下の段。
	 * どちらも無ければ (ルート直下のコンテンツ)「ホーム」。
	 */
	function locationOf(
		ancestors: GroupAncestor[],
		own: RowLocationLevel[] = [],
		ownId?: number,
		path?: string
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
			scopePlaces,
			ancestors.map((group) => group.id),
			ownId,
			path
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
		return [
			top,
			...pathCrumbs(parentPath(path)).map((dir) => ({
				label: dir.name,
				href: hrefFor(dir.path),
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
			htmlPages: hit.htmlPages,
			// 一覧の表示の索引で当たった行は、閲覧の画面と同じく階層を見せず、一覧の表示を場所にする (→ docs/search.md「画面」)。
			location: locationOf(
				hit.ancestors,
				hit.listed
					? [archiveLevel(hit.contentId, hit.folderTitle)]
					: folderLevels(hit.contentId, hit.folderTitle, hit.path),
				hit.contentId,
				hit.path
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
			const matching = shareScopes.filter(
				(scope) =>
					Number(scope.id) === hit.shareId &&
					(scope.path === '' || hit.path.startsWith(scope.path + '/'))
			);
			const depth = matching.length
				? Math.min(...matching.map((scope) => pathSegments(scope.path).length))
				: undefined;
			return {
				source: { kind: 'share', id: hit.shareId },
				path: hit.path,
				entry: hit.entry,
				location: depth !== undefined ? { levels, from: depth } : { levels }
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
					hit.containerTitle == null ? undefined : hit.contentId,
					hit.path ?? undefined
				)
			};
		})
	);
</script>

<svelte:head>
	<title>{pageTitle(m.search_title())}</title>
</svelte:head>

{#snippet sectionHeading(title: string, count: number, truncated: boolean)}
	<h2 class={['mb-2 flex items-baseline gap-2', browseGutterClass]}>
		<span class={sectionHeadingClass}>{title}</span>
		<span class="text-sm text-muted-foreground">
			{truncated
				? m.search_section_count_truncated({ count: formatNumber(count) })
				: m.common_item_count({ count: formatNumber(count) })}
		</span>
	</h2>
{/snippet}

{#snippet truncatedNote(count: number)}
	<p class={['mt-2', pageEmptyTextClass]}>
		{m.search_truncated({ count: formatNumber(count) })}
	</p>
{/snippet}

{#snippet incompleteNoteLines(margin: string)}
	{#each incompleteNotes as note, index (note)}
		<p class={[index === 0 ? margin : 'mt-2', pageEmptyTextClass]}>{note}</p>
	{/each}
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

		<!-- 範囲の場所のチップ。開いていた場所のチップが最初に入っている (→ docs/search.md「範囲」)。 -->
		<div class="mt-2.5 flex flex-wrap items-center gap-2">
			{#each scopeChips as { scope, title } (encodeSearchScope(scope))}
				{const levels = $derived(searchScopeLevels(scope.path))}
				<!-- 幅が足りなければフォルダーの名前 (頭の1字は残す) だけを縮める。階層は見分けるのに要るので縮めず、 -->
				<!-- スマートフォンの幅でだけ上限を決めて、超えた分を切り詰める。先頭の空白 (` / 2025`) は詰めずに残す。 -->
				<div class="flex h-9 min-w-0 items-center rounded-full border bg-background text-sm">
					<span class="flex min-w-0 pl-3">
						<span class="min-w-7 truncate">{title}</span>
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
					</span>
					<WithTooltip label={m.search_scope_remove_tooltip()}>
						{#snippet child({ props })}
							<button
								{...props}
								type="button"
								class="flex size-9 shrink-0 items-center justify-center rounded-full hover:bg-muted"
								aria-label={m.search_scope_remove_label({
									title: titleWithPath(title, scope.path)
								})}
								onclick={() =>
									switchScope(
										selectedScopes.filter(
											(item) => encodeSearchScope(item) !== encodeSearchScope(scope)
										)
									)
								}
							>
								<XIcon class="size-4" />
							</button>
						{/snippet}
					</WithTooltip>
				</div>
			{:else}
				<span class="text-sm text-muted-foreground">{m.search_scope_all_contents()}</span>
			{/each}
			<!-- 部品はマウスでは押し下げ・キーボードでは keydown で開き、click で開くとは限らないので、開いた通知で取りに行く。 -->
			<DropdownMenu.Root
				bind:open={menuOpen}
				onOpenChange={(open) => {
					if (open) void loadPlaces();
				}}
			>
				<DropdownMenu.Trigger class={buttonVariants({ variant: 'outline', size: 'lg' })}>
					<PlusIcon class="size-4" />{m.search_scope_add_button()}
				</DropdownMenu.Trigger>
				<DropdownMenu.Content align="start">
					{#if loadingPlaces}
						<DropdownMenu.Item disabled>
							<Spinner aria-label={m.common_loading()} />
						</DropdownMenu.Item>
					{:else}
						{const opened = $derived(data.from && !hasScope(data.from) && fromTitle)}
						<!-- 開いていた場所として出したものは、ホーム・共有の区画に重ねて出さない。 -->
						{const listed = (scope: SearchScope) =>
							hasScope(scope) ||
							(opened && encodeSearchScope(scope) === encodeSearchScope(data.from!))}
						{const homes = $derived(
							homePlaces.filter(
								(item) => !listed({ kind: 'content', id: String(item.id), path: '' })
							)
						)}
						{const shares = $derived(
							sharePlaces.filter(
								(item) => !listed({ kind: 'share', id: String(item.id), path: '' })
							)
						)}
						{#if opened && data.from}
							<DropdownMenu.Label>{m.search_scope_opened_heading()}</DropdownMenu.Label>
							{const OpenedIcon = $derived(openedIcon(data.from))}
							<DropdownMenu.Item onSelect={() => data.from && addScope(data.from)}>
								<!-- 絵柄が無くても、ほかの区画の項目と文字の始まりを揃える。 -->
								{#if OpenedIcon}
									<OpenedIcon class="size-4" />
								{:else}
									<span class="size-4 shrink-0"></span>
								{/if}
								{titleWithPath(fromTitle ?? '', data.from.path)}
							</DropdownMenu.Item>
						{/if}
						{#if homes.length}
							{#if opened}<DropdownMenu.Separator />{/if}
							<DropdownMenu.Label>{m.breadcrumb_home()}</DropdownMenu.Label>
							{#each homes as item (item.id)}
								{const Icon = $derived(homePlaceIcon(item))}
								<DropdownMenu.Item
									onSelect={() => addScope({ kind: 'content', id: String(item.id), path: '' })}
								>
									<Icon class="size-4" />{item.title}
								</DropdownMenu.Item>
							{/each}
						{/if}
						{#if shares.length}
							{#if opened || homes.length}<DropdownMenu.Separator />{/if}
							<DropdownMenu.Label>{m.shares_heading()}</DropdownMenu.Label>
							{#each shares as item (item.id)}
								<DropdownMenu.Item
									onSelect={() => addScope({ kind: 'share', id: String(item.id), path: '' })}
								>
									<HardDriveIcon class="size-4" />{item.name}
								</DropdownMenu.Item>
							{/each}
						{/if}
					{/if}
				</DropdownMenu.Content>
			</DropdownMenu.Root>
		</div>
	</div>

	{#if data.failed}
		<p class={['mt-6', pageEmptyTextClass]}>{m.search_fetch_failed()}</p>
	{:else if result && !hasHits}
		<p class={['mt-6', pageEmptyTextClass]}>{m.common_no_matches({ query: data.q.trim() })}</p>
		{@render incompleteNoteLines('mt-2')}
		{#if data.shareScopes.length > 0}
			<div class={['mt-3', browseGutterClass]}>
				<Button variant="outline" onclick={() => switchScope(data.shareScopes)}>
					{m.search_shares_too_button()}
				</Button>
			</div>
		{/if}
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
		{@render incompleteNoteLines('mt-8')}
	{/if}
</div>
