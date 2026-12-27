import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ShareDirPicker from './share-dir-picker.svelte';

const { get } = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get } }));
afterEach(() => get.mockReset());

it('初めの場所を開けないときも、共有の一覧に戻ってほかの共有を選べる', async () => {
	get.mockResolvedValue({
		error: { error: { code: 'not_found', message: 'not found' } },
		response: new Response(null, { status: 404 })
	});
	const onpick = vi.fn();
	await render(ShareDirPicker, {
		props: {
			shares: [
				{ id: 1, name: 'NAS', access: 'all', onHome: true },
				{ id: 2, name: '書類', access: 'all', onHome: true }
			],
			start: { shareId: 1, path: '写真' },
			disabledPaths: { shareId: 1, paths: [] },
			onpick
		}
	});
	await expect.element(page.getByText('見つかりません', { exact: false })).toBeVisible();
	await page.getByRole('button', { name: '共有', exact: true }).click();
	await expect.element(page.getByRole('button', { name: '書類' })).toBeVisible();
	expect(onpick).toHaveBeenLastCalledWith(null);
});
