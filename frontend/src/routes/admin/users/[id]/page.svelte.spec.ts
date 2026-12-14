import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import UserPage from './+page.svelte';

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
function field(id: string) {
	return page.elementLocator(document.getElementById(id) as HTMLElement);
}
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
		Promise.resolve({
			data: url.endsWith('/username') ? { username: 'bob' } : { role: 'admin' },
			response: new Response(null, { status: 200 })
		})
	);
	await showPage();
	await userEvent.fill(field('user-username'), 'bob');
	await page
		.getByRole('form', { name: 'ユーザー名' })
		.getByRole('button', { name: '保存する' })
		.click();
	await expect.poll(() => put.mock.calls.length).toBe(1);
	await page.getByRole('radio', { name: '管理者' }).click();
	await page.getByRole('form', { name: '権限' }).getByRole('button', { name: '保存する' }).click();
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
	const cancel = vi.fn();
	beforeNavigate.mock.calls[0][0]({
		type: 'link',
		to: { url: new URL('http://localhost/') },
		cancel
	});
	expect(cancel).toHaveBeenCalledOnce();
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
});

it('再設定の確認欄が違うと送らずに理由を示す', async () => {
	await resetDialog();
	await userEvent.fill(field('reset-password'), 'password123');
	await userEvent.fill(field('reset-password-confirm'), 'different');
	await page.getByRole('dialog').getByRole('button', { name: '保存する' }).click();
	await expect.element(page.getByText('パスワードが一致しません。')).toBeVisible();
	expect(put).not.toHaveBeenCalled();
});

it('パスワードの再設定が成功するとダイアログを閉じる', async () => {
	put.mockResolvedValue({ response: new Response(null, { status: 204 }) });
	await resetDialog();
	await userEvent.fill(field('reset-password'), 'password123');
	await userEvent.fill(field('reset-password-confirm'), 'password123');
	await page.getByRole('dialog').getByRole('button', { name: '保存する' }).click();
	await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();
	expect(put).toHaveBeenCalledWith('/api/v1/admin/users/{id}/password', {
		params: { path: { id: 2 } },
		body: { password: 'password123' }
	});
});
