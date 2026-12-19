import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import RootsPage from './+page.svelte';

const { post, pick } = vi.hoisted(() => ({ post: vi.fn(), pick: vi.fn() }));
vi.mock('$app/navigation', () => ({ goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('$app/state', () => ({
	page: { url: new URL('http://localhost/admin/roots'), data: { user: null } }
}));
vi.mock('#lib/api/client.ts', () => ({ client: { POST: post } }));
vi.mock('#lib/root-picker.ts', () => ({ pickRootFolder: pick }));

it('フォルダー選択中は追加できずキャンセルしても登録しない', async () => {
	let finish!: (value: null) => void;
	pick.mockReturnValue(
		new Promise((resolve) => {
			finish = resolve;
		})
	);
	await render(RootsPage, { params: {}, data: { roots: [] } as never });
	const button = page.getByRole('button', { name: /共有を追加\.\.\./ });
	await button.click();
	await expect.element(button).toBeDisabled();
	finish(null);
	await expect.element(button).toBeEnabled();
	expect(post).not.toHaveBeenCalled();
});
