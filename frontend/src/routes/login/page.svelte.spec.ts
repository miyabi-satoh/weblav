import { expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import LoginPage from './+page.svelte';

const { post } = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock('$app/navigation', () => ({ goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('$app/state', () => ({ page: { url: new URL('http://localhost/login') } }));
vi.mock('#lib/api/client.ts', () => ({ client: { POST: post } }));

it('パスワードが違うとエラーダイアログを表示する', async () => {
	post.mockResolvedValue({
		error: { error: { code: 'invalid_credentials', message: 'invalid' } },
		response: new Response(null, { status: 401 })
	});
	await render(LoginPage, { params: {}, data: { setupRequired: false } as never });
	await userEvent.fill(page.getByLabelText('ユーザー名'), 'alice');
	await userEvent.fill(page.getByLabelText('パスワード'), 'wrong');
	await page.getByRole('button', { name: 'ログインする' }).click();
	await expect
		.element(
			page.getByRole('alertdialog').getByText('ユーザー名またはパスワードが正しくありません。')
		)
		.toBeVisible();
	expect(post).toHaveBeenCalledWith('/api/v1/auth/login', {
		body: { username: 'alice', password: 'wrong' }
	});
});
