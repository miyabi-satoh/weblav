import { beforeEach, describe, expect, it, vi } from 'vitest';
import { load } from './+page';

const { get } = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get } }));

const ok = (scopeTitles: string[]) => ({
	response: new Response(null, { status: 200 }),
	data: { scopeTitles, items: [] }
});
const failure = (status: number) => ({ response: new Response(null, { status }) });
const scope = (id: string) => ({ kind: 'content', id, path: '' });

async function loadSearch() {
	return (
		load as unknown as (event: unknown) => Promise<{
			scopes: ReturnType<typeof scope>[];
			scopeTitles: string[];
			failed: boolean;
		}>
	)({
		url: new URL('http://localhost/search?q=test&scope=c1&scope=c2'),
		parent: async () => ({})
	});
}

beforeEach(() => get.mockReset());

describe('検索画面の読み込み', () => {
	it.each([401, 403, 404])('個別の確認が %i の範囲だけを外して検索し直す', async (status) => {
		get
			.mockResolvedValueOnce(failure(500))
			.mockResolvedValueOnce(failure(status))
			.mockResolvedValueOnce(ok(['残す']))
			.mockResolvedValueOnce(ok(['残す']));
		const result = await loadSearch();
		expect(result.scopes).toEqual([scope('2')]);
		expect(result.scopeTitles).toEqual(['残す']);
		expect(result.failed).toBe(false);
		expect(get).toHaveBeenCalledTimes(4);
		expect(get.mock.calls[3][1].params.query).toEqual({ q: 'test', scope: ['c2'] });
	});

	it.each(['network', 'server'])('%s の失敗では範囲を残す', async (kind) => {
		get.mockResolvedValueOnce(failure(500));
		if (kind === 'network')
			get
				.mockRejectedValueOnce(new TypeError('Failed to fetch'))
				.mockRejectedValueOnce(new TypeError('Failed to fetch'));
		else get.mockResolvedValue(failure(503));
		const result = await loadSearch();
		expect(result.scopes).toEqual([scope('1'), scope('2')]);
		expect(result.failed).toBe(true);
		expect(result.scopeTitles).toEqual(['', '']);
		expect(get).toHaveBeenCalledTimes(3);
	});

	it.each([
		{ name: '見つからない', user: {}, scope: '', files: [], shareScopes: ['1', '2'] },
		{ name: '見つかった', user: {}, scope: '', files: [{}], shareScopes: [] },
		{ name: '範囲を選んでいる', user: {}, scope: '&scope=c1', files: [], shareScopes: [] },
		{ name: '未ログイン', user: null, scope: '', files: [], shareScopes: [] }
	])('範囲なしで見つからないときだけ、見られる共有を返す ($name)', async (given) => {
		get.mockImplementation(async (url: string) => ({
			response: new Response(null, { status: 200 }),
			data:
				url === '/api/v1/shares'
					? [{ id: 1 }, { id: 2 }]
					: { scopeTitles: [], contents: [], files: given.files, shares: [], links: [] }
		}));
		const result = await (
			load as unknown as (event: unknown) => Promise<{ shareScopes: { id: string }[] }>
		)({
			url: new URL(`http://localhost/search?q=test${given.scope}`),
			parent: async () => ({ user: given.user })
		});
		expect(result.shareScopes.map(({ id }) => id)).toEqual(given.shareScopes);
	});
});
