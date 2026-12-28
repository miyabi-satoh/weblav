import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import RootPage from './+page.svelte';
import { failure, field, navigateAway, ok } from '#lib/spec-support.ts';

const { beforeNavigate, put } = vi.hoisted(() => ({ beforeNavigate: vi.fn(), put: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { PUT: put } }));
vi.mock('$app/navigation', () => ({ beforeNavigate, goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('$app/state', () => ({
	page: { url: new URL('http://localhost/admin/roots/1'), data: { user: null } }
}));
afterEach(() => put.mockReset());

const root = {
	id: 1,
	name: '教材',
	path: '/srv',
	editorAccess: 'read',
	userAccess: [],
	excludePatterns: '',
	onHome: true,
	status: 'available',
	contentCount: 0
};

it('共有の名前を変更して離れるときは確認する', async () => {
	await render(RootPage, { params: { id: '1' }, data: { root, users: [] } as never });
	await userEvent.fill(field('root-name'), '別の名前');
	const cancel = navigateAway(beforeNavigate);
	expect(cancel).toHaveBeenCalledOnce();
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
});

it('閲覧画面へのリンクは共有を開く', async () => {
	await render(RootPage, {
		params: { id: '42' },
		data: { root: { ...root, id: 42 }, users: [] } as never
	});
	await expect
		.element(page.getByRole('link', { name: '閲覧画面で開く' }))
		.toHaveAttribute('href', '/shares/42');
});

it('表示しないもののパターンはダイアログの保存で送り、保存された値を区画に出す', async () => {
	put.mockResolvedValue(ok({ ...root, excludePatterns: 'saved/' }));
	await render(RootPage, { params: { id: '1' }, data: { root, users: [] } as never });
	await page.getByRole('button', { name: '編集... 表示しないもの' }).click();
	const dialog = page.getByRole('dialog');
	await userEvent.fill(dialog.getByRole('textbox'), 'private/ ');
	await dialog.getByRole('button', { name: '保存', exact: true }).click();
	await expect.element(dialog).not.toBeInTheDocument();
	await expect.element(page.getByText('saved/', { exact: true })).toBeVisible();
	expect(put).toHaveBeenCalledExactlyOnceWith('/api/v1/admin/roots/{id}/exclude', {
		params: { path: { id: 1 } },
		body: { excludePatterns: 'private/ ' }
	});
});

it('「ホームに表示」は切り替えるとすぐ保存し、失敗したら元の向きに戻す', async () => {
	await render(RootPage, { params: { id: '1' }, data: { root, users: [] } as never });
	const toggle = page.getByRole('switch', { name: 'ホームに表示' });
	await expect.element(toggle).toBeChecked();

	put.mockResolvedValueOnce(ok({ ...root, onHome: false }));
	await toggle.click();
	await expect.element(toggle).not.toBeChecked();
	expect(put).toHaveBeenCalledExactlyOnceWith('/api/v1/admin/roots/{id}/home', {
		params: { path: { id: 1 } },
		body: { onHome: false }
	});

	put.mockResolvedValueOnce(failure(500, 'internal_error'));
	await toggle.click();
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	await expect.element(toggle).not.toBeChecked();
});
