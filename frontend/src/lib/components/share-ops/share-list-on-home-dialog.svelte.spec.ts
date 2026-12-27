import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ShareListOnHomeDialog from './share-list-on-home-dialog.svelte';

const { post } = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { POST: post } }));
afterEach(() => post.mockReset());

it('非表示のグループから外れることを伝えてから載せる。戻さない公開範囲では伝えない', async () => {
	const place = { kind: 'hiddenGroup', title: '旅行' };
	post.mockResolvedValueOnce({
		data: { restores: { title: '2025年の写真', place }, restoresAsPrivate: null },
		response: new Response()
	});
	const ondone = vi.fn();
	await render(ShareListOnHomeDialog, {
		props: {
			target: { name: '写真', path: '写真', isDir: true, listed: false },
			shareId: 2,
			ondone
		}
	});
	const note = page.getByText(
		'このフォルダーは、非表示のグループ「旅行」に登録されています。載せると、グループから外れてホームに表示されます。'
	);
	await expect.element(note).toBeVisible();
	await page.getByRole('radio', { name: '作成者のみ' }).click();
	await expect.element(note).not.toBeInTheDocument();
	await page.getByRole('radio', { name: 'ログインした人' }).click();
	await expect.element(note).toBeVisible();

	post.mockResolvedValueOnce({ data: {}, response: new Response(null, { status: 201 }) });
	await page.getByRole('button', { name: '載せる' }).click();
	await expect.poll(() => ondone.mock.calls.length).toBe(1);
	expect(post).toHaveBeenLastCalledWith('/api/v1/shares/{id}/list-on-home', {
		params: { path: { id: 2 } },
		body: { path: '写真', visibility: 'authenticated' }
	});
	await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();
	expect(post).toHaveBeenCalledTimes(2);
});
