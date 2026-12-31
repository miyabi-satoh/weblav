import { afterEach, expect, it, vi } from 'vitest';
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
const { state } = vi.hoisted(() => ({
	state: {
		params: {},
		data: { user: null } as { user: object | null },
		state: {},
		url: new URL('http://localhost/')
	}
}));
vi.mock('$app/state', () => ({
	page: state,
	navigating: { to: null }
}));

const EMPTY_TEXT = '表示できるコンテンツはありません。';

afterEach(() => {
	state.data = { user: null };
	state.url = new URL('http://localhost/');
});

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
		// コンテンツと共有は別のものなので、共有が並んでも、コンテンツがないことを出す。
		await expect.element(page.getByText(EMPTY_TEXT)).toBeVisible();
		// 並べない共有があっても、一覧への入口は置かない。
		expect(document.querySelector('a[href="/shares"]')).toBeNull();
	}
);

it.each([
	{
		who: 'このパソコンで開いた管理者',
		role: 'admin',
		host: 'localhost',
		shares: [],
		offered: true
	},
	{
		who: '共有がある管理者',
		role: 'admin',
		host: 'localhost',
		shares: [{ id: 1, name: 'A', access: 'all', onHome: false }],
		offered: false
	},
	{ who: 'ほかの端末の管理者', role: 'admin', host: '192.168.1.5', shares: [], offered: false },
	{ who: '一般ユーザー', role: 'user', host: 'localhost', shares: [], offered: false },
	{
		who: '共有を取得できない管理者',
		role: 'admin',
		host: 'localhost',
		shares: null,
		offered: false
	}
])(
	'共有が無いホームで、追加できる人にだけ「共有を追加...」を出す ($who)',
	async ({ role, host, shares, offered }) => {
		state.data = { user: { id: 1, role, windowSession: false } };
		state.url = new URL(`http://${host}/`);
		await render(HomePage, {
			params: {},
			data: {
				siteSettings: { siteName: '学習室', homeHeading: '' },
				contents: [],
				shares,
				sort: 'default'
			} as never
		});
		await expect.element(page.getByText('学習室')).toBeVisible();
		const button = expect.element(page.getByRole('button', { name: '共有を追加...' }));
		if (offered) await button.toBeVisible();
		else await button.not.toBeInTheDocument();
		await expect.element(page.getByText(EMPTY_TEXT)).toBeVisible();
	}
);
