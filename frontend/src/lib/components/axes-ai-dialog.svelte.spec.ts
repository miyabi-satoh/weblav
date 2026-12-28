import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import AxesAiDialog from './axes-ai-dialog.svelte';
import { field, ok } from '#lib/spec-support.ts';

const { get, put, post } = vi.hoisted(() => ({ get: vi.fn(), put: vi.fn(), post: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, PUT: put, POST: post } }));
const props = { contentId: 5, onimported: async () => {} };

/** プロンプトの材料を返す。 */
async function promptSource(url: string) {
	if (url.endsWith('/dir-levels')) return ok([]);
	if (url.endsWith('/filename-words')) return ok({ itemCount: 0, words: [] });
	return ok({ itemCount: 0, relPaths: [] });
}

/** 答えを貼って、予告の画面まで進める。 */
async function openPreview() {
	await expect.element(page.getByRole('button', { name: 'プロンプトをコピー' })).toBeVisible();
	await userEvent.fill(field('axes-ai-answer'), '{"axes": []}');
	await page.getByRole('button', { name: '確認', exact: true }).click();
	await expect.element(page.getByRole('button', { name: 'インポート', exact: true })).toBeVisible();
}

afterEach(() => {
	get.mockReset();
	put.mockReset();
	post.mockReset();
});

it('インポートの途中で閉じて開き直しても、もう一度インポートできる', async () => {
	get.mockImplementation(promptSource);
	post.mockResolvedValue(
		ok({ itemCount: 12345, axes: [{ name: '年度', matched: 1234 }], examples: [] })
	);
	put.mockReturnValue(new Promise(() => {}));
	const dialog = await render(AxesAiDialog, { ...props, open: true });
	await openPreview();
	await expect.element(page.getByText(/12,345\s件のうち\s1,234\s件/)).toBeVisible();
	await page.getByRole('button', { name: 'インポート', exact: true }).click();
	await expect.element(page.getByRole('button', { name: '戻る' })).toBeDisabled();

	await dialog.rerender({ open: false });
	await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();
	await dialog.rerender({ open: true });
	await openPreview();
	await expect.element(page.getByRole('button', { name: '戻る' })).toBeEnabled();
	await expect.element(page.getByRole('button', { name: 'インポート', exact: true })).toBeEnabled();
});

it('閉じる前の読み込みの失敗を、開き直した画面に出さない', async () => {
	let failStale = () => {};
	const stale = new Promise((_, reject) => {
		failStale = () => reject(new Error('届かない'));
	});
	get.mockReturnValue(stale);
	const dialog = await render(AxesAiDialog, { ...props, open: true });
	await expect.poll(() => get.mock.calls.length).toBe(3);
	await dialog.rerender({ open: false });
	await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();
	get.mockImplementation(promptSource);
	await dialog.rerender({ open: true });
	const copy = page.getByRole('button', { name: 'プロンプトをコピー' });
	await expect.element(copy).toBeVisible();

	failStale();
	// 失敗の扱いと画面の更新が終わるまで待つ
	await new Promise((resolve) => setTimeout(resolve));
	expect(page.getByRole('alert').query()).toBeNull();
	expect(copy.query()).not.toBeNull();
});
