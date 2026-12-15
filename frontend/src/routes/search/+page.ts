import { client } from '#lib/api/client.ts';
import { fetchOrNull } from '#lib/api/load.ts';
import {
	decodeSearchScope,
	encodeSearchScope,
	searchScopesFromQuery,
	type SearchScope
} from '#lib/search-scope.ts';
import type { PageLoad } from './$types';

// 語と範囲は URL に持つ (→ docs/search.md)。打ちながら探すので、取れなくても画面ごとエラーにはせず、
// 結果の場所に理由を出す。`from` は検索を開く前にいた場所で、そのチップを外しても「＋ 場所」の一覧に出すため。
export const load: PageLoad = async ({ parent, url }) => {
	await parent();
	const q = url.searchParams.get('q') ?? '';
	let scopes = searchScopesFromQuery(url);
	const from = decodeSearchScope(url.searchParams.get('from') ?? '');
	if (q.trim() === '' && scopes.length === 0) {
		return { q, scopes, from, scopeTitles: [], result: null, failed: false };
	}
	// 語が空でも範囲があれば問い合わせる。チップに出す名前が要るため。
	let response = await fetchOrNull(searchRequest(q, scopes));
	// 範囲の場所が開けない (消えた・ログインが切れた) ときは、どれが開けないかを1つずつ確かめて外し、探し直す。
	// 範囲を持ったままだと、どの語でも失敗し続けるため。
	if (response === null && scopes.length > 0) {
		const valid = await Promise.all(scopes.map((scope) => fetchOrNull(searchRequest('', [scope]))));
		scopes = scopes.filter((_, index) => valid[index] !== null);
		response =
			q.trim() === '' && scopes.length === 0 ? null : await fetchOrNull(searchRequest(q, scopes));
	}
	return {
		q,
		scopes,
		from,
		scopeTitles: response?.scopeTitles ?? [],
		result: q.trim() === '' ? null : response,
		failed: q.trim() !== '' && response === null
	};
};

function searchRequest(q: string, scopes: SearchScope[]) {
	return client.GET('/api/v1/search', {
		params: { query: { q, scope: scopes.map(encodeSearchScope) } }
	});
}
