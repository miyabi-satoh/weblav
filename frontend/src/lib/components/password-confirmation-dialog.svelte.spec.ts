import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import PasswordConfirmationDialog from './password-confirmation-dialog.svelte';
import { passwordConfirmation } from '#lib/password-confirmation.svelte.ts';

const { post } = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { POST: post } }));
afterEach(() => {
	passwordConfirmation.settle(false);
	post.mockReset();
});

it('誤ったパスワードはダイアログの中に表示し打ち直せる', async () => {
	post.mockResolvedValue({
		error: { error: { code: 'invalid_credentials', message: '' } },
		response: new Response(null, { status: 401 })
	});
	await render(PasswordConfirmationDialog);
	const result = passwordConfirmation.request();
	await userEvent.fill(page.getByLabelText('現在のパスワード'), 'wrong');
	await page.getByRole('button', { name: '確認する' }).click();
	await expect
		.element(page.getByRole('dialog').getByText('ユーザー名またはパスワードが正しくありません。'))
		.toBeVisible();
	await page.getByRole('button', { name: 'キャンセル' }).click();
	await expect(result).resolves.toBe(false);
});

it('パスワードを確認すると待っている操作へ成功を返す', async () => {
	post.mockResolvedValue({ response: new Response(null, { status: 204 }) });
	await render(PasswordConfirmationDialog);
	const result = passwordConfirmation.request();
	await userEvent.fill(page.getByLabelText('現在のパスワード'), 'password123');
	await page.getByRole('button', { name: '確認する' }).click();
	await expect(result).resolves.toBe(true);
	expect(post).toHaveBeenCalledWith('/api/v1/auth/confirm-password', {
		body: { password: 'password123' }
	});
});
