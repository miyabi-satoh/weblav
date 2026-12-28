import { afterEach, describe, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import RecoverPage from './+page.svelte';
import { field, navigateAway, ok } from '#lib/spec-support.ts';

const { beforeNavigate, goto, refreshAll, post } = vi.hoisted(() => ({
	beforeNavigate: vi.fn(),
	goto: vi.fn(),
	refreshAll: vi.fn(),
	post: vi.fn()
}));
vi.mock('$app/navigation', () => ({ beforeNavigate, goto, refreshAll }));
vi.mock('$app/state', () => ({ page: { data: { user: null } } }));
vi.mock('#lib/api/client.ts', () => ({ client: { POST: post } }));

/** 戻し終えて、新しいリカバリコードを見せたところまで進める。 */
async function recover() {
	post.mockResolvedValue(
		ok({
			user: { id: 1, username: 'alice', role: 'user', hasRecoveryCode: true },
			recoveryCode: 'AAAAA-BBBBB-CCCCC-DDDDD'
		})
	);
	await render(RecoverPage);
	for (const [id, value] of [
		['username', 'alice'],
		['recovery-code', 'ZZZZZ-ZZZZZ-ZZZZZ-ZZZZZ'],
		['new-password', 'new-password'],
		['new-password-confirm', 'new-password']
	]) {
		await userEvent.fill(field(id), value);
	}
	await page.getByRole('button', { name: 'パスワードを再設定' }).click();
	await expect.element(page.getByText('AAAAA-BBBBB-CCCCC-DDDDD')).toBeVisible();
}

describe('recover page', () => {
	afterEach(() => {
		beforeNavigate.mockReset();
		goto.mockReset();
		post.mockReset();
	});

	it('asks before leaving while the new code has not been kept', async () => {
		await recover();
		const to = new URL('http://localhost/');
		const cancel = navigateAway(beforeNavigate, to);

		expect(cancel).toHaveBeenCalled();
		await expect.element(page.getByText('リカバリコードを保管せずに移動しますか？')).toBeVisible();
		await page.getByRole('button', { name: '移動' }).click();
		await expect.poll(() => goto.mock.calls.length).toBe(1);
		expect(goto).toHaveBeenCalledWith(to);
	});

	it('does not ask before the code is shown', async () => {
		await render(RecoverPage);
		const cancel = navigateAway(beforeNavigate, new URL('http://localhost/login'));

		expect(cancel).not.toHaveBeenCalled();
	});

	it('一般ユーザーは再設定後にホームへ移る', async () => {
		await recover();
		const writeText = vi.fn().mockResolvedValue(undefined);
		Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
		try {
			await page.getByRole('button', { name: 'コピー' }).click();
			await page.getByRole('button', { name: '保管しました' }).click();
			await expect.poll(() => goto.mock.calls.length).toBe(1);
			expect(goto).toHaveBeenCalledWith('/');
		} finally {
			delete (navigator as { clipboard?: unknown }).clipboard;
		}
	});
});
