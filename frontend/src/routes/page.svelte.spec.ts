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
	{ onHome: [true, true], rows: ['A', 'B'], showAll: false },
	{ onHome: [true, false], rows: ['A'], showAll: true },
	{ onHome: [false, false], rows: [], showAll: true }
])(
	'ホームに並べる共有だけを出し、並べないものがあれば一覧へつなぐ ($onHome)',
	async ({ onHome, rows, showAll }) => {
		await render(HomePage, {
			params: {},
			data: {
				siteSettings: { siteName: '', homeHeading: '' },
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
		const section = page.getByRole('region', { name: '共有' });
		await expect.element(section).toBeVisible();
		for (const name of ['A', 'B']) {
			const row = expect.element(section.getByRole('link', { name, exact: true }));
			if (rows.includes(name)) await row.toBeVisible();
			else await row.not.toBeInTheDocument();
		}
		const link = section.getByRole('link', { name: '共有をすべて表示' });
		if (showAll) await expect.element(link).toHaveAttribute('href', '/shares');
		else await expect.element(link).not.toBeInTheDocument();
	}
);
