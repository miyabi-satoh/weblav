import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import UsersPage from './+page.svelte';
import { field } from '#lib/spec-support.ts';

const { post } = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock('$app/navigation', () => ({ goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('$app/state', () => ({ page: { params: {}, data: { user: { id: 1 } } } }));
vi.mock('#lib/api/client.ts', () => ({ client: { POST: post } }));

const users = [
	{
		id: 1,
		username: 'alice',
		role: 'admin',
		createdAt: '2026-01-01T00:00:00Z',
		privateContentCount: 0,
		isOwner: false
	}
];
async function openCreate() {
	await render(UsersPage, { params: {}, data: { users } as never });
	await page.getByRole('button', { name: 'ユーザーを追加...' }).click();
	await userEvent.fill(field('user-username'), 'alice');
	await userEvent.fill(field('user-password'), 'password123');
}
afterEach(() => post.mockReset());

it('自分の行にあなたと表示しリンクと操作メニューを出さない', async () => {
	await render(UsersPage, { params: {}, data: { users } as never });
	const row = page.getByRole('row', { name: /alice \(あなた\)/ });
	await expect.element(row).toBeVisible();
	expect(row.element().querySelector('a, button')).toBeNull();
});

it('確認パスワードが違うと欄の下に示して追加を押せなくし、直すと戻す', async () => {
	await openCreate();
	await userEvent.fill(field('user-password-confirm'), 'different');
	await expect.element(page.getByText('パスワードが一致しません。')).toBeVisible();
	await expect.element(field('user-password-confirm')).toHaveAttribute('aria-invalid', 'true');
	const submit = page.getByRole('button', { name: '追加', exact: true });
	await expect.element(submit).toBeDisabled();
	await userEvent.fill(field('user-password-confirm'), 'password123');
	await expect.element(page.getByText('パスワードが一致しません。')).not.toBeInTheDocument();
	await expect.element(submit).toBeEnabled();
});

it('使用済みの名前では理由を示し入力したダイアログを残す', async () => {
	post.mockResolvedValue({
		error: {
			error: {
				code: 'invalid_request_body',
				message: '',
				detail: { kind: 'usernameTaken', name: 'alice' }
			}
		},
		response: new Response(null, { status: 422 })
	});
	await openCreate();
	await userEvent.fill(field('user-password-confirm'), 'password123');
	await page.getByRole('button', { name: '追加' }).click();
	await expect
		.element(
			page.getByRole('alertdialog').getByText('ユーザー名「alice」はすでに使用されています。')
		)
		.toBeVisible();
	await page.getByRole('alertdialog').getByRole('button', { name: '閉じる' }).click();
	await expect.element(page.getByRole('dialog', { name: 'ユーザーを追加' })).toBeVisible();
	await expect.element(field('user-username')).toHaveValue('alice');
});

it('追加を送っている間は、ダイアログを閉じられない', async () => {
	post.mockReturnValue(new Promise(() => {}));
	await openCreate();
	const dialog = page.getByRole('dialog');
	await expect.element(dialog.getByRole('button', { name: '閉じる' })).toBeVisible();
	await userEvent.fill(field('user-password-confirm'), 'password123');
	await dialog.getByRole('button', { name: '追加' }).click();
	await expect.element(dialog.getByRole('button', { name: 'キャンセル' })).toBeDisabled();
	await expect.element(dialog.getByRole('button', { name: '閉じる' })).not.toBeInTheDocument();
});
