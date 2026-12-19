import { expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import RootPage from './+page.svelte';

const { beforeNavigate } = vi.hoisted(() => ({ beforeNavigate: vi.fn() }));
vi.mock('$app/navigation', () => ({ beforeNavigate, goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('$app/state', () => ({
	page: { url: new URL('http://localhost/admin/roots/1'), data: { user: null } }
}));
it('共有の名前を変更して離れるときは確認する', async () => {
	const root = {
		id: 1,
		name: '教材',
		path: '/srv',
		editorAccess: 'read',
		userAccess: [],
		excludePatterns: '',
		status: 'available',
		contentCount: 0
	};
	await render(RootPage, { params: { id: '1' }, data: { root, users: [] } as never });
	await userEvent.fill(
		page.elementLocator(document.getElementById('root-name') as HTMLElement),
		'別の名前'
	);
	const cancel = vi.fn();
	beforeNavigate.mock.calls[0][0]({
		type: 'link',
		to: { url: new URL('http://localhost/') },
		cancel
	});
	expect(cancel).toHaveBeenCalledOnce();
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
});

it('閲覧画面へのリンクは共有を開く', async () => {
	const root = {
		id: 42,
		name: '教材',
		path: '/srv',
		editorAccess: 'read',
		userAccess: [],
		excludePatterns: '',
		status: 'available',
		contentCount: 0
	};
	await render(RootPage, { params: { id: '42' }, data: { root, users: [] } as never });
	await expect
		.element(page.getByRole('link', { name: '閲覧画面で開く' }))
		.toHaveAttribute('href', '/shares/42');
});
