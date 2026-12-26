import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import HomePage from './+page.svelte';

vi.mock('$app/navigation', () => ({
	beforeNavigate: vi.fn(),
	goto: vi.fn(),
	refreshAll: vi.fn(),
	pushState: vi.fn(),
	replaceState: vi.fn()
}));
vi.mock('$app/state', () => ({
	page: { params: {}, data: { user: null }, state: {}, url: new URL('http://localhost/') },
	navigating: { to: null }
}));

it('サイト設定のサイト名とホームの見出しを表示する', async () => {
	await render(HomePage, {
		params: {},
		data: {
			siteSettings: { siteName: '学習室', homeHeading: 'ようこそ' },
			contents: [],
			shares: [],
			sort: 'default'
		} as never
	});
	await expect.element(page.getByText('学習室')).toBeVisible();
	await expect.element(page.getByRole('heading', { level: 1, name: 'ようこそ' })).toBeVisible();
});

it.each([
	{ onHome: [true, true], rows: ['A', 'B'] },
	{ onHome: [true, false], rows: ['A'] },
	{ onHome: [false, false], rows: [] }
])(
	'ホームに並べる共有だけを出し、1つも無ければ区画ごと出さない ($onHome)',
	async ({ onHome, rows }) => {
		await render(HomePage, {
			params: {},
			data: {
				siteSettings: { siteName: '学習室', homeHeading: '' },
				contents: [],
				shares: onHome.map((value, index) => ({
					id: index + 1,
					name: ['A', 'B'][index],
					access: 'all',
					onHome: value
				})),
				sort: 'default'
			} as never
		});
		await expect.element(page.getByText('学習室')).toBeVisible();
		const heading = expect.element(page.getByRole('heading', { level: 2, name: '共有' }));
		if (rows.length > 0) await heading.toBeVisible();
		else await heading.not.toBeInTheDocument();
		for (const name of ['A', 'B']) {
			const row = expect.element(page.getByRole('link', { name, exact: true }));
			if (rows.includes(name)) await row.toBeVisible();
			else await row.not.toBeInTheDocument();
		}
		// 並べない共有があっても、一覧への入口は置かない。
		expect(document.querySelector('a[href="/shares"]')).toBeNull();
	}
);
