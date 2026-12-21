/**
 * アーカイブの一覧の要求のクエリと、区切りの続きの取り方 (→ docs/archive.md「一覧の API を区切って返す」)。
 * 閲覧の画面と編集ページのファイルのタブで同じ形にする。
 */

import { client } from '#lib/api/client.ts';
import type { components } from '#lib/api/schema.js';
import type { ChunkFetch, RenewFetch, ShuffleFetch } from '#lib/archive-paged-list.svelte.ts';
import { ARCHIVE_CHUNK_SIZE } from '#lib/archive-paged-list.svelte.ts';
import { LIST_FILTER_QUERY } from '#lib/list-filter.ts';
import { PREVIEW_QUERY } from '#lib/preview-query.ts';
import { withQuery } from '#lib/href.ts';

type ArchiveViewItem = components['schemas']['ArchiveViewItem'];
type ExcludedItem = components['schemas']['ExcludedItem'];

/**
 * 画面の URL の軸の絞り込み (`?科目=国語`)。共有されたリンクの形は変えないので、画面の URL は軸の名前をそのままキーにする。
 * 並び順 (`sort`)・名前の語 (`filter`)・開いているもの (`preview`) は軸でない。
 */
export function axisFilters(url: URL, reserved: string[] = []): Record<string, string> {
	const skip = new Set(['sort', LIST_FILTER_QUERY, PREVIEW_QUERY, ...reserved]);
	return Object.fromEntries([...url.searchParams].filter(([key]) => !skip.has(key)));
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

/** 閲覧用の一覧の、区切りの続きの取り方。 */
export function viewChunks(id: number): ChunkFetch<ArchiveViewItem> {
	return async (snapshot, offset, signal) => {
		const { data, response } = await client.GET('/api/v1/contents/{id}/archive/page', {
			params: { path: { id }, query: { snapshot, offset, limit: ARCHIVE_CHUNK_SIZE } },
			signal
		});
		if (response.status === 409) return { expired: true };
		if (!data) throw new Error(`archive page failed: ${response.status}`);
		return data;
	};
}

/** 閲覧用の一覧を、同じ条件で最初から取り直す口 (結果が捨てられた後に続けて鳴らすため)。 */
export function viewRenew(
	id: number,
	filters: Record<string, string>,
	sort: string,
	nameFilter: string
): RenewFetch<ArchiveViewItem> {
	return async () => {
		const { data } = await client.GET(
			'/api/v1/contents/{id}/archive',
			archiveListInit(id, filters, sort, nameFilter)
		);
		return data ?? null;
	};
}

/** 管理用の一覧を、同じ条件で最初から取り直す口。 */
export function manageRenew(
	id: number,
	filters: Record<string, string>,
	sort: string,
	nameFilter: string
): RenewFetch<ArchiveViewItem> {
	return async () => {
		const { data } = await client.GET(
			'/api/v1/contents/{id}/manage-archive',
			archiveListInit(id, filters, sort, nameFilter)
		);
		return data ?? null;
	};
}

/** 管理用の一覧の、区切りの続きの取り方。 */
export function manageChunks(id: number): ChunkFetch<ArchiveViewItem> {
	return async (snapshot, offset, signal) => {
		const { data, response } = await client.GET('/api/v1/contents/{id}/manage-archive/page', {
			params: { path: { id }, query: { snapshot, offset, limit: ARCHIVE_CHUNK_SIZE } },
			signal
		});
		if (response.status === 409) return { expired: true };
		if (!data) throw new Error(`manage archive page failed: ${response.status}`);
		return data;
	};
}

/** 対象外のタブの一覧の、区切りの続きの取り方。 */
export function excludedChunks(id: number): ChunkFetch<ExcludedItem> {
	return async (snapshot, offset, signal) => {
		const { data, response } = await client.GET('/api/v1/contents/{id}/excluded-items/page', {
			params: { path: { id }, query: { snapshot, offset, limit: ARCHIVE_CHUNK_SIZE } },
			signal
		});
		if (response.status === 409) return { expired: true };
		if (!data) throw new Error(`excluded items page failed: ${response.status}`);
		return data;
	};
}

/** 閲覧用の一覧の、音声の行を混ぜた結果の作り方 (→ docs/archive.md「音声のシャッフル」)。 */
export function viewShuffle(id: number): ShuffleFetch<ArchiveViewItem> {
	return async (snapshot) => {
		const { data, response } = await client.GET('/api/v1/contents/{id}/archive/shuffle', {
			params: { path: { id }, query: { snapshot, limit: ARCHIVE_CHUNK_SIZE } }
		});
		if (response.status === 409) return { expired: true };
		if (!data) throw new Error(`archive shuffle failed: ${response.status}`);
		return data;
	};
}

/** 管理用の一覧の、音声の行を混ぜた結果の作り方。 */
export function manageShuffle(id: number): ShuffleFetch<ArchiveViewItem> {
	return async (snapshot) => {
		const { data, response } = await client.GET('/api/v1/contents/{id}/manage-archive/shuffle', {
			params: { path: { id }, query: { snapshot, limit: ARCHIVE_CHUNK_SIZE } }
		});
		if (response.status === 409) return { expired: true };
		if (!data) throw new Error(`manage archive shuffle failed: ${response.status}`);
		return data;
	};
}
