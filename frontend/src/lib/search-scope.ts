import type { ReadonlyURL } from '$app/state';
import type { components } from '#lib/api/schema.js';
import { resolve } from '$app/paths';
import { withQuery } from '#lib/href.ts';
import { parentPath } from '#lib/relative-path.ts';
import { LEVEL_SEPARATOR } from '#lib/row-location.ts';

/**
 * 検索の範囲の場所 (→ docs/search.md「範囲」)。`content` はグループ・フォルダー・アーカイブ・リンクの一覧の id、
 * `share` は共有の id。`path` はフォルダーか共有の中の階層で、全体なら空。
 */
export type SearchScope = { kind: 'content' | 'share'; id: string; path: string };

/** URL と API の `scope` の値。`c12`・`c5:2024/2`・`s3:資料/2024` の形。 */
export function encodeSearchScope(scope: SearchScope): string {
	return `${scope.kind === 'content' ? 'c' : 's'}${scope.id}${scope.path ? `:${scope.path}` : ''}`;
}

/** 同じ場所か。 */
export function isSameScope(a: SearchScope, b: SearchScope): boolean {
	return encodeSearchScope(a) === encodeSearchScope(b);
}

/** `scope` の値を読む。手で書き換えた URL などで形が違えば `null`。 */
export function decodeSearchScope(value: string): SearchScope | null {
	const match = /^([cs])(\d+)(?::([\s\S]+))?$/.exec(value);
	return match
		? { kind: match[1] === 'c' ? 'content' : 'share', id: match[2], path: match[3] ?? '' }
		: null;
}

/**
 * 今開いている閲覧ページを、検索の範囲にしたもの。範囲にならない画面 (ホームなど) は `null`。
 * フォルダーやアーカイブの中のリンクの一覧のページは、その一覧を入れているフォルダーの階層かアーカイブにする。
 */
export function searchScopeOf(
	routeId: string | null,
	params: Record<string, string>,
	url: ReadonlyURL
): SearchScope | null {
	switch (routeId) {
		case '/groups/[id]':
		case '/archives/[id]':
			return { kind: 'content', id: params.id, path: '' };
		case '/folders/[id]':
			return withPath(params.id, url.searchParams.get('path') ?? '');
		case '/shares/[id]':
			return withSharePath(params.id, url.searchParams.get('path') ?? '');
		case '/links/[id]': {
			if (url.searchParams.has('item')) return { kind: 'content', id: params.id, path: '' };
			// ホームなどに置いたショートカットの一覧は、その一覧自身を範囲にする。
			const path = url.searchParams.get('path');
			if (path === null) return { kind: 'content', id: params.id, path: '' };
			return withPath(params.id, parentPath(path));
		}
		default:
			return null;
	}
}

/**
 * 切り替えに出す範囲の名前の、フォルダーの名前の後ろに続ける階層。フォルダーの中の階層でなければ、どちらも空。
 * 同じ名前の階層 (`2024` など) を見分けられるよう最後の2段までを出し、それより上は `…` に詰める。
 * 上の段 (`upper`) と最後の段 (`last`) は、画面がスマートフォンの幅で別々の上限で切り詰める (→ docs/search.md「範囲」)。
 */
export function searchScopeLevels(path: string | undefined): { upper: string; last: string } {
	if (!path) return { upper: '', last: '' };
	const parts = path.split('/');
	const upper = parts.length > 2 ? ['…', parts[parts.length - 2]] : parts.slice(0, -1);
	return {
		upper: upper.map((part) => `${LEVEL_SEPARATOR}${part}`).join(''),
		last: `${LEVEL_SEPARATOR}${parts[parts.length - 1]}`
	};
}

/** 検索の画面の URL に載っている範囲。 */
export function searchScopesFromQuery(url: ReadonlyURL): SearchScope[] {
	return [...new Set(url.searchParams.getAll('scope'))].flatMap((value) => {
		const scope = decodeSearchScope(value);
		return scope ? [scope] : [];
	});
}

function withPath(id: string, path: string): SearchScope {
	return { kind: 'content', id, path };
}

function withSharePath(id: string, path: string): SearchScope {
	return { kind: 'share', id, path };
}

/** どれかの区画に当たりがあるか。 */
export function hasSearchHits(result: components['schemas']['SearchResponse']): boolean {
	return (
		result.contents.length + result.files.length + result.shares.length + result.links.length > 0
	);
}

/** 検索の画面への href。`from` は検索を開く前にいた場所 (ヘッダーの虫眼鏡で開いたときだけ)。 */
export function searchHref(
	q: string,
	scopes: SearchScope[],
	from: SearchScope | null = null
): string {
	return withQuery(resolve('search'), {
		...(q === '' ? {} : { q }),
		scope: scopes.map(encodeSearchScope),
		...(from ? { from: encodeSearchScope(from) } : {})
	});
}
