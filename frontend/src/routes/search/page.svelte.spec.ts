import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import { field } from '#lib/spec-support.ts';
import SearchPage from './+page.svelte';

const { goto, refreshAll } = vi.hoisted(() => ({ goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('$app/navigation', () => ({ goto, refreshAll }));
vi.mock('$app/state', () => ({
	page: { url: new URL('http://localhost/search?scope=c3&from=c3') }
}));

afterEach(() => {
	goto.mockReset();
	refreshAll.mockReset();
});

it('閲覧ページから開いた場所を外せる', async () => {
	await render(SearchPage, {
		params: {},
		data: {
			q: '',
			scopes: [{ kind: 'content', id: '3', path: '' }],
			from: { kind: 'content', id: '3', path: '' },
			scopeTitles: ['教材'],
			result: null,
			failed: false,
			user: null
		} as never
	});
	await page.getByRole('button', { name: '教材 を外す' }).click();
	await expect.poll(() => goto.mock.calls.length).toBe(1);
	const url = new URL(goto.mock.calls[0][0], 'http://localhost');
	expect(url.searchParams.getAll('scope')).toEqual([]);
	expect(url.searchParams.get('from')).toBe('c3');
});

it('結果が届く前に続けて外した場所は、どちらも範囲に残らない', async () => {
	await render(SearchPage, {
		params: {},
		data: {
			q: '高速',
			scopes: [
				{ kind: 'content', id: '3', path: '' },
				{ kind: 'content', id: '4', path: '' }
			],
			from: null,
			scopeTitles: ['教材', '音楽'],
			result: null,
			failed: false,
			shareScopes: [],
			user: null
		} as never
	});
	await page.getByRole('button', { name: '教材 を外す' }).click();
	await expect.element(page.getByRole('button', { name: '教材 を外す' })).not.toBeInTheDocument();
	await page.getByRole('button', { name: '音楽 を外す' }).click();
	await expect.poll(() => goto.mock.calls.length).toBe(2);
	const url = new URL(goto.mock.calls[1][0], 'http://localhost');
	expect(url.searchParams.getAll('scope')).toEqual([]);
});

it('失敗した検索は、同じ語のまま Enter で探し直せる', async () => {
	await render(SearchPage, {
		params: {},
		data: {
			q: '高速',
			scopes: [],
			from: null,
			scopeTitles: [],
			result: null,
			failed: true,
			shareScopes: [],
			user: null
		} as never
	});
	await userEvent.click(field('search-query'));
	await userEvent.keyboard('{Enter}');
	await expect.poll(() => refreshAll.mock.calls.length).toBe(1);
	expect(goto).not.toHaveBeenCalled();
});

it('見つからないとき、共有のすべてを範囲に足して探し直せる', async () => {
	await render(SearchPage, {
		params: {},
		data: {
			q: '高速',
			scopes: [],
			from: null,
			scopeTitles: [],
			result: { contents: [], files: [], shares: [], links: [], scopeTitles: [] },
			failed: false,
			shareScopes: [
				{ kind: 'share', id: '1', path: '' },
				{ kind: 'share', id: '2', path: '' }
			],
			user: { id: 1 }
		} as never
	});
	await expect.element(page.getByText('つながっていない共有')).not.toBeInTheDocument();
	await page.getByRole('button', { name: '共有の中も探す' }).click();
	await expect.poll(() => goto.mock.calls.length).toBe(1);
	const url = new URL(goto.mock.calls[0][0], 'http://localhost');
	expect(url.searchParams.get('q')).toBe('高速');
	expect(url.searchParams.getAll('scope')).toEqual(['s1', 's2']);
});

it('つながらないフォルダーと共有を飛ばしたことを、見つからないときにも伝える', async () => {
	await render(SearchPage, {
		params: {},
		data: {
			q: '高速',
			scopes: [
				{ kind: 'share', id: '1', path: '' },
				{ kind: 'share', id: '2', path: '' }
			],
			from: null,
			scopeTitles: ['NAS', '音楽'],
			result: {
				contents: [],
				files: [],
				shares: [],
				links: [],
				scopeTitles: ['NAS', '音楽'],
				foldersUnreachable: true,
				sharesUnreachable: true
			},
			failed: false,
			shareScopes: [],
			user: { id: 1 }
		} as never
	});
	await expect
		.element(page.getByText('つながっていないフォルダーは検索されませんでした。'))
		.toBeVisible();
	await expect
		.element(page.getByText('つながっていない共有は検索されませんでした。'))
		.toBeVisible();
});
