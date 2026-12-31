import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import RecoveryCodeDialog from './recovery-code-dialog.svelte';
import RecoveryCodeLeaveConfirm from './recovery-code-leave-confirm.svelte';
import { runWithLeaveConfirm } from '#lib/leave-guard.svelte.ts';
import { navigateAway } from '#lib/spec-support.ts';

const { beforeNavigate, goto } = vi.hoisted(() => ({ beforeNavigate: vi.fn(), goto: vi.fn() }));
vi.mock('$app/navigation', () => ({ beforeNavigate, goto, refreshAll: vi.fn() }));
afterEach(() => {
	beforeNavigate.mockReset();
	goto.mockReset();
	vi.restoreAllMocks();
});

it('defers an action until the active guard confirms and cancels it on dismissal', async () => {
	const discard = vi.fn();
	const action = vi.fn();
	await render(RecoveryCodeLeaveConfirm, { props: { active: true, ondiscard: discard } });
	runWithLeaveConfirm(action);
	await page.getByRole('button', { name: 'キャンセル' }).click();
	expect(action).not.toHaveBeenCalled();
	runWithLeaveConfirm(action);
	await page.getByRole('button', { name: '移動' }).click();
	await expect.poll(() => action.mock.calls.length).toBe(1);
	expect(discard).toHaveBeenCalledOnce();
});

it('戻る操作を止めたときは、履歴を動かして続ける', async () => {
	const go = vi.spyOn(history, 'go').mockImplementation(() => {});
	await render(RecoveryCodeLeaveConfirm, { props: { active: true, ondiscard: vi.fn() } });
	const cancel = vi.fn();
	beforeNavigate.mock.calls[0][0]({
		type: 'popstate',
		delta: -1,
		to: { url: new URL('http://localhost/') },
		cancel
	});
	expect(cancel).toHaveBeenCalledOnce();
	await page.getByRole('button', { name: '移動' }).click();
	await expect.poll(() => go.mock.calls).toEqual([[-1]]);
	expect(goto).not.toHaveBeenCalled();
});

it('ダイアログのリカバリコードを保管する前に離れようとすると確認し、コードを残せる', async () => {
	await render(RecoveryCodeDialog, {
		props: { code: 'AAAAA-BBBBB-CCCCC-DDDDD', username: 'alice' }
	});
	expect(navigateAway(beforeNavigate)).toHaveBeenCalledOnce();
	const confirm = page.getByRole('alertdialog', {
		name: 'リカバリコードを保管せずに移動しますか？'
	});
	await confirm.getByRole('button', { name: 'キャンセル' }).click();
	await expect.element(confirm).not.toBeInTheDocument();
	await expect.element(page.getByText('AAAAA-BBBBB-CCCCC-DDDDD')).toBeVisible();
	expect(goto).not.toHaveBeenCalled();
});

it('守るものが2つあるときは、確認を1つずつ出す', async () => {
	const first = await render(RecoveryCodeLeaveConfirm, {
		props: { active: true, ondiscard: () => first.rerender({ active: false }) }
	});
	await render(RecoveryCodeLeaveConfirm, { props: { active: true, ondiscard: vi.fn() } });
	// SvelteKit と同じく、登録したものを順に呼ぶ。
	const leave = () => {
		const to = { url: new URL('http://localhost/') };
		for (const [callback] of beforeNavigate.mock.calls) {
			callback({ type: 'link', to, cancel: vi.fn() });
		}
	};
	goto.mockImplementationOnce(leave);
	leave();
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	expect(document.querySelectorAll('[role="alertdialog"]')).toHaveLength(1);
	await page.getByRole('button', { name: '移動' }).click();
	await expect.poll(() => goto.mock.calls.length).toBe(1);
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	await page.getByRole('button', { name: '移動' }).click();
	await expect.poll(() => goto.mock.calls.length).toBe(2);
});
