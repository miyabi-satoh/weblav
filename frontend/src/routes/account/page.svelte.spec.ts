import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import AccountPage from './+page.svelte';

const { put, success } = vi.hoisted(() => ({ put: vi.fn(), success: vi.fn() }));
vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { PUT: put } }));
vi.mock('svelte-sonner', () => ({ toast: { success } }));
const me = {
	id: 1,
	username: 'alice',
	isOwner: false,
	windowSession: false,
	hasRecoveryCode: true,
	recoveryCodeCreatedAt: '2026-01-01T00:00:00Z'
};
function field(id: string) {
	return page.elementLocator(document.getElementById(id) as HTMLElement);
}
afterEach(() => {
	put.mockReset();
	success.mockReset();
});

it('ユーザー名を保存して成功を知らせる', async () => {
	put.mockResolvedValue({ params: {}, data: {}, response: new Response(null, { status: 200 }) });
	await render(AccountPage, { params: {}, data: { me } as never });
	await userEvent.fill(field('account-username'), 'bob');
	await page
		.getByRole('form', { name: 'ユーザー名' })
		.getByRole('button', { name: '保存する' })
		.click();
	await expect.poll(() => success.mock.calls.length).toBe(1);
	expect(put).toHaveBeenCalledWith('/api/v1/auth/username', { body: { username: 'bob' } });
});

it('パスワードを保存して成功を知らせる', async () => {
	put.mockResolvedValue({ params: {}, data: {}, response: new Response(null, { status: 200 }) });
	await render(AccountPage, { params: {}, data: { me } as never });
	await userEvent.fill(field('account-new-password'), 'new-password');
	await userEvent.fill(field('account-new-password-confirm'), 'new-password');
	await page
		.getByRole('form', { name: 'パスワード' })
		.getByRole('button', { name: '保存する' })
		.click();
	await expect.poll(() => success.mock.calls.length).toBe(1);
	expect(put).toHaveBeenCalledWith('/api/v1/auth/password', {
		body: { newPassword: 'new-password' }
	});
});

it('リカバリコードの作成日と作り直す操作を表示する', async () => {
	await render(AccountPage, { params: {}, data: { me } as never });
	await expect.element(page.getByText(/に作成しました。/)).toBeVisible();
	await expect.element(page.getByRole('button', { name: '作り直す...' })).toBeVisible();
});

it('パスワードの確かめ直しをやめると、失敗を知らせずに書きかけを残す', async () => {
	// 確かめ直しをやめると、client は断られた応答をそのまま返す (→ #lib/api/client.ts)
	put.mockResolvedValue({
		error: { error: { code: 'password_confirmation_required', message: '' } },
		response: new Response(null, { status: 403 })
	});
	await render(AccountPage, { params: {}, data: { me } as never });
	await userEvent.fill(field('account-username'), 'bob');
	await page
		.getByRole('form', { name: 'ユーザー名' })
		.getByRole('button', { name: '保存する' })
		.click();
	await expect.poll(() => put.mock.calls.length).toBe(1);
	await expect.element(field('account-username')).toHaveValue('bob');
	await expect.element(page.getByRole('alertdialog')).not.toBeInTheDocument();
	expect(success).not.toHaveBeenCalled();
});
