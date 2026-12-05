import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import RecoveryCodeLeaveConfirm from './recovery-code-leave-confirm.svelte';
import { runWithLeaveConfirm } from '#lib/leave-guard.svelte.ts';

vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn() }));

it('defers an action until the active guard confirms and cancels it on dismissal', async () => {
	const discard = vi.fn();
	const action = vi.fn();
	await render(RecoveryCodeLeaveConfirm, { props: { active: true, ondiscard: discard } });
	runWithLeaveConfirm(action);
	await page.getByRole('button', { name: 'キャンセル' }).click();
	expect(action).not.toHaveBeenCalled();
	runWithLeaveConfirm(action);
	await page.getByRole('button', { name: '移動する' }).click();
	await expect.poll(() => action.mock.calls.length).toBe(1);
	expect(discard).toHaveBeenCalledOnce();
});
