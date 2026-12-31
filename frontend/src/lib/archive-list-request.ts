/**
 * アーカイブの一覧の要求のクエリと、区切りの続きの取り方 (→ docs/archive.md「一覧の API を区切って返す」)。
 * 閲覧の画面と編集ページのファイルのタブで同じ形にする。
 */

import { client } from '#lib/api/client.ts';
import type { components } from '#lib/api/schema.js';
import * as m from '#lib/paraglide/messages.js';
import type {
	Chunk,
	ChunkFetch,
	FirstChunk,
	RenewFetch,
	ShuffleFetch
} from '#lib/archive-paged-list.svelte.ts';
import { ARCHIVE_CHUNK_SIZE } from '#lib/archive-paged-list.svelte.ts';
import { type ArchiveSort, parseArchiveSort } from '#lib/archive-sort.ts';
import { LIST_FILTER_QUERY } from '#lib/list-filter.ts';
import { PREVIEW_QUERY } from '#lib/preview-query.ts';
import { withQuery } from '#lib/href.ts';

type ArchiveViewItem = components['schemas']['ArchiveViewItem'];
type ExcludedItem = components['schemas']['ExcludedItem'];
type ArchiveAxis = components['schemas']['ArchiveAxisResponse'];

/**
 * 画面の URL の軸の絞り込み (`?科目=国語`)。共有されたリンクの形は変えないので、画面の URL は軸の名前をそのままキーにする。
 * 並び順 (`sort`)・名前の語 (`filter`)・開いているもの (`preview`) は軸でない。
 */
function axisFilters(url: URL): Record<string, string> {
	const skip = new Set(['sort', LIST_FILTER_QUERY, PREVIEW_QUERY]);
	return Object.fromEntries([...url.searchParams].filter(([key]) => !skip.has(key)));
}

/**
 * 画面の URL が表す、一覧の条件。軸名に一致しないキーはサーバー側が無視するため、ここで検証せずそのまま渡す
 * (→ docs/archive.md「エンドポイント一覧」、共有されたリンクを壊さないため)。
 */
export function archiveListConditions(url: URL): {
	filters: Record<string, string>;
	sort: ArchiveSort;
	nameFilter: string;
} {
	return {
		filters: axisFilters(url),
		sort: parseArchiveSort(url.searchParams.get('sort')),
		nameFilter: url.searchParams.get(LIST_FILTER_QUERY) ?? ''
	};
}

/**
 * クエリで選ばれている、軸の選択肢。どの選択肢にも一致しない値はサーバーが無視するので
 * (→ docs/archive.md「エンドポイント一覧」)、画面も絞り込み中として扱わない。
 */
export function selectedAxisOption(axis: ArchiveAxis, filters: Record<string, string>) {
	const current = filters[axis.name];
	return axis.options.find((option) => option.value === current);
}

/** 軸で絞り込んでいるか。 */
export function hasAxisFilters(axes: ArchiveAxis[], filters: Record<string, string>): boolean {
	return axes.some((axis) => selectedAxisOption(axis, filters) !== undefined);
}

/**
 * 並べるものが無いときの文言。絞り込んでいないのに「絞り込みに一致しない」と言わないよう、理由で分ける。
 * `nothing` は、フォルダーそのものに並べるものが無いときの、画面ごとの文言。
 */
export function archiveEmptyMessage(
	view: { axes: ArchiveAxis[]; folderMissing: boolean },
	filters: Record<string, string>,
	nothing: string
): string {
	if (view.folderMissing) return m.error_detail_archive_folder_missing();
	return hasAxisFilters(view.axes, filters) ? m.archive_view_empty() : nothing;
}

/**
 * サーバーへ送るクエリ。軸の絞り込みは `axis.<軸名>` にして、区切りの引数などと取り違えないようにする
 * (→ docs/archive.md「一覧の API を区切って返す」)。空の値は送らない。
 */
function archiveListQuery(
	filters: Record<string, string>,
	extra: Record<string, string>
): Record<string, string> {
	const query: Record<string, string> = {};
	for (const [name, value] of Object.entries(filters)) query[`axis.${name}`] = value;
	for (const [key, value] of Object.entries(extra)) if (value.trim() !== '') query[key] = value;
	return query;
}

/**
 * 一覧の最初の区切りを求める `client.GET` の引数。閲覧用と管理用で同じ形。
 * utoipa が軸の名前をキーにしたクエリを型にできず、生成された型ではこの API の `query` が `never` になる (→ schema.d.ts のコメント)。
 * 実行時は openapi-fetch がオブジェクトをそのまま URL に載せるので、型だけキャストする。
 * クエリは `withQuery` で組む。openapi-fetch の既定はキーをエスケープしないので、`&`・`#`・`+`・`=` を含む軸名
 * (`axis.Q&A`) が別のキーに割れて絞り込みが効かないため。
 */
export function archiveListInit(
	id: number,
	filters: Record<string, string>,
	sort: string,
	nameFilter: string
): { params: { path: { id: number } } } {
	return {
		params: {
			path: { id },
			query: archiveListQuery(filters, { sort, [LIST_FILTER_QUERY]: nameFilter })
		},
		querySerializer: (query: Record<string, string>) => withQuery('', query)
	} as unknown as { params: { path: { id: number } } };
}

/** 区切りの続き・混ぜた結果の応答を読む。サーバーが結果を捨てていたら (409) `expired`。`name` は失敗の記録に残す名前。 */
function resultOrExpired<T>(
	{ data, response }: { data?: T; response: Response },
	name: string
): T | { expired: true } {
	if (response.status === 409) return { expired: true };
	if (!data) throw new Error(`${name} failed: ${response.status}`);
	return data;
}

type ApiResponse<T> = Promise<{ data?: T; response: Response }>;

type PageInit = {
	params: { path: { id: number }; query: { snapshot: string; offset: number; limit: number } };
	signal: AbortSignal;
};

/** 区切りの続きの取り方。`get` はその一覧の口を呼ぶ。 */
function chunks<T>(
	id: number,
	name: string,
	get: (init: PageInit) => ApiResponse<Chunk<T>>
): ChunkFetch<T> {
	return async (snapshot, offset, signal) => {
		const result = await get({
			params: { path: { id }, query: { snapshot, offset, limit: ARCHIVE_CHUNK_SIZE } },
			signal
		});
		return resultOrExpired(result, name);
	};
}

/** 閲覧用の一覧の、区切りの続きの取り方。 */
export function viewChunks(id: number): ChunkFetch<ArchiveViewItem> {
	return chunks(id, 'archive page', (init) =>
		client.GET('/api/v1/contents/{id}/archive/page', init)
	);
}

/** 管理用の一覧の、区切りの続きの取り方。 */
export function manageChunks(id: number): ChunkFetch<ArchiveViewItem> {
	return chunks(id, 'manage archive page', (init) =>
		client.GET('/api/v1/contents/{id}/manage-archive/page', init)
	);
}

/** 対象外のタブの一覧の、区切りの続きの取り方。 */
export function excludedChunks(id: number): ChunkFetch<ExcludedItem> {
	return chunks(id, 'excluded items page', (init) =>
		client.GET('/api/v1/contents/{id}/excluded-items/page', init)
	);
}

type RenewArgs = Parameters<typeof archiveListInit>;

/** 一覧を同じ条件で最初から取り直す口 (結果が捨てられた後に続けて鳴らすため)。`args` は `archiveListInit` の引数。 */
function renew(
	args: RenewArgs,
	get: (init: ReturnType<typeof archiveListInit>) => ApiResponse<FirstChunk<ArchiveViewItem>>
): RenewFetch<ArchiveViewItem> {
	return async () => (await get(archiveListInit(...args))).data ?? null;
}

/** 閲覧用の一覧を取り直す口。 */
export function viewRenew(...args: RenewArgs): RenewFetch<ArchiveViewItem> {
	return renew(args, (init) => client.GET('/api/v1/contents/{id}/archive', init));
}

/** 管理用の一覧を取り直す口。 */
export function manageRenew(...args: RenewArgs): RenewFetch<ArchiveViewItem> {
	return renew(args, (init) => client.GET('/api/v1/contents/{id}/manage-archive', init));
}

type ShuffleInit = {
	params: { path: { id: number }; query: { snapshot: string; limit: number } };
};

/** 音声の行を混ぜた結果の作り方 (→ docs/archive.md「音声のシャッフル」)。 */
function shuffle(
	id: number,
	name: string,
	get: (init: ShuffleInit) => ApiResponse<FirstChunk<ArchiveViewItem>>
): ShuffleFetch<ArchiveViewItem> {
	return async (snapshot) => {
		const result = await get({
			params: { path: { id }, query: { snapshot, limit: ARCHIVE_CHUNK_SIZE } }
		});
		return resultOrExpired(result, name);
	};
}

/** 閲覧用の一覧の、音声の行を混ぜた結果の作り方。 */
export function viewShuffle(id: number): ShuffleFetch<ArchiveViewItem> {
	return shuffle(id, 'archive shuffle', (init) =>
		client.GET('/api/v1/contents/{id}/archive/shuffle', init)
	);
}

/** 管理用の一覧の、音声の行を混ぜた結果の作り方。 */
export function manageShuffle(id: number): ShuffleFetch<ArchiveViewItem> {
	return shuffle(id, 'manage archive shuffle', (init) =>
		client.GET('/api/v1/contents/{id}/manage-archive/shuffle', init)
	);
}
