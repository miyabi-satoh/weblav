import { withQuery } from '#lib/href.ts';
import * as m from '#lib/paraglide/messages.js';

/** ホームとグループの一覧の並び順 (→ docs/ui.md「ホーム・グループ・フォルダー・アーカイブの並び順」)。 */
export type BrowseSort = 'title' | 'new' | 'old';

const DEFAULT_BROWSE_SORT: BrowseSort = 'title';

/** ドロップダウンに出す順。`label` は表示言語の切り替えに追従させるため関数のまま持つ。 */
export const SORT_OPTIONS: { value: BrowseSort; label: () => string }[] = [
	{ value: 'title', label: m.browse_sort_title },
	{ value: 'new', label: m.browse_sort_new },
	{ value: 'old', label: m.browse_sort_old }
];

/**
 * URL クエリの値を並び順として読む。知らない値は既定として扱う
 * (サーバー側と同じ扱い。共有されたリンクを壊さないため → docs/ui.md「ホーム・グループ・フォルダー・アーカイブの並び順」)。
 */
export function parseBrowseSort(value: string | null): BrowseSort {
	return value === 'new' || value === 'old' ? value : DEFAULT_BROWSE_SORT;
}

/**
 * 並び順を付けた URL を組み立てる。既定のときはクエリを付けない。
 * `base` は `resolve()` の戻り値を渡すこと (呼び出し側で静的に解決させるため)。
 * `rest` は並び順を変えても残すクエリ (ページ内の絞り込みの語など)。
 */
export function browseSortHref(
	base: string,
	sort: BrowseSort,
	rest: Record<string, string> = {}
): string {
	return withQuery(base, { ...sortQuery(sort), ...rest });
}

/**
 * フォルダーの中を辿る一覧 (フォルダー・共有の中) の、パス `path` ('' は直下) の一覧への href。
 * `rest` は並び順とパスの後ろに載せるクエリ (並び順を変えるときに残す絞り込みなど)。
 */
export function browsePathHref(
	base: string,
	sort: BrowseSort,
	path: string,
	rest: Record<string, string> = {}
): string {
	return browseSortHref(base, sort, { ...(path === '' ? {} : { path }), ...rest });
}

/** URL に載せる並び順のクエリ。既定のときは載せない。 */
export function sortQuery(sort: BrowseSort): Record<string, string> {
	return sort === DEFAULT_BROWSE_SORT ? {} : { sort };
}
