import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import UserPage from './+page.svelte';
import { field, navigateAway, ok } from '#lib/spec-support.ts';

const { put, beforeNavigate, success } = vi.hoisted(() => ({
	put: vi.fn(),
	beforeNavigate: vi.fn(),
	success: vi.fn()
}));
vi.mock('$app/navigation', () => ({ beforeNavigate, goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { PUT: put } }));
vi.mock('svelte-sonner', () => ({ toast: { success } }));
const target = {
	id: 2,
	username: 'alice',
	role: 'user',
	createdAt: '2026-01-01T00:00:00Z',
	privateContentCount: 0,
	isOwner: false
};
async function showPage() {
	await render(UserPage, { params: { id: '2' }, data: { target } as never });
}
async function resetDialog() {
	await showPage();
	await page.getByRole('button', { name: 'パスワードを再設定...' }).click();
}
afterEach(() => {
	put.mockReset();
	beforeNavigate.mockReset();
	success.mockReset();
});

it('ユーザー名と権限はそれぞれの区画から保存する', async () => {
	put.mockImplementation((url: string) =>
		Promise.resolve(ok(url.endsWith('/username') ? { username: 'bob' } : { role: 'admin' }))
	);
	await showPage();
	await userEvent.fill(field('user-username'), 'bob');
	await page
		.getByRole('form', { name: 'ユーザー名' })
		.getByRole('button', { name: '保存' })
		.click();
	await expect.poll(() => put.mock.calls.length).toBe(1);
	await page.getByRole('radio', { name: '管理者' }).click();
	await page.getByRole('form', { name: '権限' }).getByRole('button', { name: '保存' }).click();
	await expect.poll(() => put.mock.calls.length).toBe(2);
	expect(put.mock.calls[0]).toEqual([
		'/api/v1/admin/users/{id}/username',
		{ params: { path: { id: 2 } }, body: { username: 'bob' } }
	]);
	expect(put.mock.calls[1]).toEqual([
		'/api/v1/admin/users/{id}/role',
		{ params: { path: { id: 2 } }, body: { role: 'admin' } }
	]);
});

it('保存前に画面を離れようとすると確認する', async () => {
	await showPage();
	await userEvent.fill(field('user-username'), 'bob');
	const cancel = navigateAway(beforeNavigate);
	expect(cancel).toHaveBeenCalledOnce();
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
});

it('再設定の確認欄が違うと理由を示して保存を押せなくする', async () => {
	await resetDialog();
	await userEvent.fill(field('reset-password'), 'password123');
	await userEvent.fill(field('reset-password-confirm'), 'different');
	await expect.element(page.getByText('パスワードが一致しません。')).toBeVisible();
	await expect
		.element(page.getByRole('dialog').getByRole('button', { name: '保存' }))
		.toBeDisabled();
});

it('パスワードの再設定が成功するとダイアログを閉じる', async () => {
	put.mockResolvedValue(ok(undefined, 204));
	await resetDialog();
	await userEvent.fill(field('reset-password'), 'password123');
	await userEvent.fill(field('reset-password-confirm'), 'password123');
	await page.getByRole('dialog').getByRole('button', { name: '保存' }).click();
	await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();
	expect(put).toHaveBeenCalledWith('/api/v1/admin/users/{id}/password', {
		params: { path: { id: 2 } },
		body: { password: 'password123' }
	});
});

it('再設定を送っている間は、ダイアログを閉じられない', async () => {
	const { promise, resolve } = Promise.withResolvers<unknown>();
	put.mockReturnValue(promise);
	await resetDialog();
	const dialog = page.getByRole('dialog');
	await expect.element(dialog.getByRole('button', { name: '閉じる' })).toBeVisible();
	await userEvent.fill(field('reset-password'), 'password123');
	await userEvent.fill(field('reset-password-confirm'), 'password123');
	await dialog.getByRole('button', { name: '保存' }).click();
	await expect.element(dialog.getByRole('button', { name: 'キャンセル' })).toBeDisabled();
	await expect.element(dialog.getByRole('button', { name: '閉じる' })).not.toBeInTheDocument();

	resolve(ok(undefined, 204));
	await expect.element(dialog).not.toBeInTheDocument();
});
