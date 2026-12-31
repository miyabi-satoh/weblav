// ADR: ブラウザーで流す (名前を .svelte.spec.ts にする)。ページの link と読み込みの記録を見るため。
import { afterEach, expect, it, vi } from 'vitest';
import { reloadPage } from './reload-page';

const HEALTH = '/api/v1/health';
const chunk = (name: string) => `${location.origin}/_app/immutable/chunks/${name}.js`;

/** 取れなかったファイルの link を置く。`rel` は、ブラウザーが実際に取りに行かない値にする。 */
function addLink(href: string) {
	const link = document.createElement('link');
	link.rel = 'x-test';
	link.href = href;
	document.head.append(link);
}

/** 応答を確かめる要求には `health` を、画面のファイルには `file` を返す。取り直したファイルを `calls` に並べる。 */
function mockFetch(health: () => Response, file = () => new Response('')) {
	const calls: string[] = [];
	vi.spyOn(window, 'fetch').mockImplementation(async (url, init) => {
		if (url === HEALTH) return health();
		calls.push(`${init?.cache} ${String(url)}`);
		return file();
	});
	return calls;
}

afterEach(() => {
	document.querySelectorAll('link[rel="x-test"]').forEach((link) => link.remove());
	vi.restoreAllMocks();
});

it('取れなかった画面のファイルだけを、キャッシュを通さずに取り直してから読み込み直す', async () => {
	for (const name of ['failed', 'empty', 'loaded']) addLink(chunk(name));
	addLink(`${location.origin}/favicon-test.svg`);
	vi.spyOn(performance, 'getEntriesByType').mockReturnValue([
		{ name: chunk('empty'), decodedBodySize: 0 },
		{ name: chunk('loaded'), decodedBodySize: 10 }
	] as unknown as PerformanceEntryList);
	const calls = mockFetch(() => new Response(null, { status: 204 }));

	await reloadPage(() => calls.push('reload'));

	expect(calls).toEqual([`reload ${chunk('empty')}`, `reload ${chunk('failed')}`, 'reload']);
});

it('取り直しに失敗しても、読み込み直す', async () => {
	addLink(chunk('failed'));
	const calls = mockFetch(
		() => new Response(null, { status: 204 }),
		() => {
			throw new TypeError('Load failed');
		}
	);

	await reloadPage(() => calls.push('reload'));

	expect(calls).toEqual([`reload ${chunk('failed')}`, 'reload']);
});

it.each([
	[
		'応答がない',
		() => {
			throw new TypeError('Load failed');
		}
	],
	['リバースプロキシだけが応答する', () => new Response('', { status: 502 })]
])('%s間は、読み込み直さない', async (_name, health) => {
	addLink(chunk('failed'));
	const calls = mockFetch(health);

	await reloadPage(() => calls.push('reload'));

	expect(calls).toEqual([]);
});
