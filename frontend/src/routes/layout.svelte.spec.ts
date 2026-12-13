import { createRawSnippet } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import RootLayout from './+layout.svelte';

const { goto, state } = vi.hoisted(() => ({
	goto: vi.fn(),
	state: {
		url: new URL('http://localhost/'),
		route: { id: '/' },
		params: {},
		state: {},
		error: null,
		data: { user: null }
	}
}));
vi.mock('$app/navigation', () => ({
	goto,
	refreshAll: vi.fn(),
	beforeNavigate: vi.fn(),
	afterNavigate: vi.fn(),
	pushState: vi.fn(),
	replaceState: vi.fn()
}));
vi.mock('$app/state', () => ({ page: state, navigating: { to: null } }));
const children = createRawSnippet(() => ({ render: () => '<p>本文</p>' }));
afterEach(() => {
	document.cookie = 'WEBLAV_LOCALE=; Max-Age=0; path=/';
	document.documentElement.lang = 'en';
	goto.mockReset();
	state.url = new URL('http://localhost/');
});

it('error クエリの理由を知らせてクエリを取り除く', async () => {
	state.url = new URL('http://localhost/?error=not_found&keep=1');
	await render(RootLayout, { children });
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	await expect.poll(() => goto.mock.calls.length).toBe(1);
	expect(goto.mock.calls[0][0].search).toBe('?keep=1');
	expect(goto.mock.calls[0][1]).toEqual({ replace: true, reset: false });
});

it('表示言語の cookie がなければ日本語のブラウザー言語を html に反映する', async () => {
	document.cookie = 'WEBLAV_LOCALE=; Max-Age=0; path=/';
	await render(RootLayout, { children });
	await expect.poll(() => document.documentElement.lang).toBe('ja');
});

it('英語の表示言語 cookie があれば html に英語を反映する', async () => {
	document.cookie = 'WEBLAV_LOCALE=en; path=/';
	await render(RootLayout, { children });
	await expect.poll(() => document.documentElement.lang).toBe('en');
});
