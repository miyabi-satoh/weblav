import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import AccountPage from './+page.svelte';
import { shareJobs } from '#lib/share-jobs.svelte.ts';
import { failure, field, ok } from '#lib/spec-support.ts';

const { put, del, success } = vi.hoisted(() => ({
	put: vi.fn(),
	del: vi.fn(),
	success: vi.fn()
}));
vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { PUT: put, DELETE: del } }));
vi.mock('svelte-sonner', () => ({ toast: { success } }));
const me = {
	id: 1,
	username: 'alice',
	isOwner: false,
	windowSession: false,
	hasRecoveryCode: true,
	recoveryCodeCreatedAt: '2026-01-01T00:00:00Z'
};
afterEach(() => {
	shareJobs.clear();
	put.mockReset();
	del.mockReset();
	success.mockReset();
});

/** ページを開き、ユーザー名を `username` にして保存を押す。 */
async function saveUsername(username: string) {
	await render(AccountPage, { params: {}, data: { me } as never });
	await userEvent.fill(field('account-username'), username);
	await page
		.getByRole('form', { name: 'ユーザー名' })
		.getByRole('button', { name: '保存' })
		.click();
}

it('ユーザー名を保存して成功を知らせる', async () => {
	put.mockResolvedValue(ok({}));
	await saveUsername('bob');
	await expect.poll(() => success.mock.calls.length).toBe(1);
	expect(put).toHaveBeenCalledWith('/api/v1/auth/username', { body: { username: 'bob' } });
});

it('パスワードを保存して成功を知らせる', async () => {
	put.mockResolvedValue(ok({}));
	await render(AccountPage, { params: {}, data: { me } as never });
	await userEvent.fill(field('account-new-password'), 'new-password');
	await userEvent.fill(field('account-new-password-confirm'), 'new-password');
	await page
		.getByRole('form', { name: 'パスワード' })
		.getByRole('button', { name: '保存' })
		.click();
	await expect.poll(() => success.mock.calls.length).toBe(1);
	expect(put).toHaveBeenCalledWith('/api/v1/auth/password', {
		body: { newPassword: 'new-password' }
	});
});

it('確認欄が違うと理由を示して保存を押せなくする', async () => {
	await render(AccountPage, { params: {}, data: { me } as never });
	await userEvent.fill(field('account-new-password'), 'new-password');
	await userEvent.fill(field('account-new-password-confirm'), 'different');
	await expect.element(page.getByText('パスワードが一致しません。')).toBeVisible();
	await expect
		.element(page.getByRole('form', { name: 'パスワード' }).getByRole('button', { name: '保存' }))
		.toBeDisabled();
});

it('リカバリコードの作成日と作り直す操作を表示する', async () => {
	await render(AccountPage, { params: {}, data: { me } as never });
	await expect.element(page.getByText(/に作成しました。/)).toBeVisible();
	await expect.element(page.getByRole('button', { name: '作り直す...' })).toBeVisible();
});

it('パスワードの確かめ直しをやめると、失敗を知らせずに書きかけを残す', async () => {
	// 確かめ直しをやめると、client は断られた応答をそのまま返す (→ #lib/api/client.ts)
	put.mockResolvedValue(failure(403, 'password_confirmation_required'));
	await saveUsername('bob');
	await expect.poll(() => put.mock.calls.length).toBe(1);
	await expect.element(field('account-username')).toHaveValue('bob');
	await expect.element(page.getByRole('alertdialog')).not.toBeInTheDocument();
	expect(success).not.toHaveBeenCalled();
});

it('アカウントを削除すると、共有の処理の進み具合を追うのをやめる', async () => {
	del.mockResolvedValue({ response: new Response(null, { status: 204 }) });
	await render(AccountPage, { params: {}, data: { me } as never });
	shareJobs.track('job', 'copy', { name: 'a', count: 1 });
	await page.getByRole('button', { name: '削除...' }).click();
	await page.getByRole('alertdialog').getByRole('button', { name: '削除' }).click();
	await expect.element(page.getByRole('alertdialog')).not.toBeInTheDocument();
	expect(del).toHaveBeenCalledWith('/api/v1/auth/account');
	expect(shareJobs.jobs).toEqual([]);
});
