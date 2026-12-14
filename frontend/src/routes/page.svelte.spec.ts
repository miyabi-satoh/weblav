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
