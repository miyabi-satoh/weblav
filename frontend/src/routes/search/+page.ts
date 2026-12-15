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
	// 範囲を持ったままだと、どの語でも失敗し続けるため。外すのは、開けないと返った (401・403・404) 場所だけにする。
	// つながらない・サーバーのエラーで外すと、一時の失敗で利用者の選んだ範囲が消えるため。
	let scopeTitles = response?.scopeTitles ?? [];
	if (response === null && scopes.length > 0) {
		const probes = await Promise.all(scopes.map((scope) => probeScope(scope)));
		const kept = scopes.flatMap((scope, index) =>
			probes[index].kind === 'gone' ? [] : [{ scope, probe: probes[index] }]
		);
		scopes = kept.map(({ scope }) => scope);
		scopeTitles = kept.map(({ probe }) => (probe.kind === 'ok' ? probe.title : ''));
		if (kept.length < probes.length) {
			response =
				q.trim() === '' && scopes.length === 0 ? null : await fetchOrNull(searchRequest(q, scopes));
			scopeTitles = response?.scopeTitles ?? scopeTitles;
		}
	}
	return {
		q,
		scopes,
		from,
		scopeTitles,
		result: q.trim() === '' ? null : response,
		failed: q.trim() !== '' && response === null
	};
};

function searchRequest(q: string, scopes: SearchScope[]) {
	return client.GET('/api/v1/search', {
		params: { query: { q, scope: scopes.map(encodeSearchScope) } }
	});
}

type Probe = { kind: 'ok'; title: string } | { kind: 'gone' } | { kind: 'failed' };

/** 範囲の1つを確かめる。開ければその名前、開けないと返れば `gone`、ほかの失敗は `failed`。 */
async function probeScope(scope: SearchScope): Promise<Probe> {
	try {
		const { data, response } = await searchRequest('', [scope]);
		if (response.ok && data != null) return { kind: 'ok', title: data.scopeTitles[0] ?? '' };
		return { kind: [401, 403, 404].includes(response.status) ? 'gone' : 'failed' };
	} catch {
		return { kind: 'failed' };
	}
}
