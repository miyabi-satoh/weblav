import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import { noResponseMessage } from '#lib/api/errors.ts';
import ErrorPage from './+error.svelte';

const { state, reloadPage } = vi.hoisted(() => ({
	state: { status: 404, error: { message: 'Not Found' } },
	reloadPage: vi.fn()
}));
vi.mock('#lib/reload-page.ts', () => ({ reloadPage }));
vi.mock('$app/state', () => ({ page: state }));

it('404 では見出しとホームへのリンクを表示する', async () => {
	await render(ErrorPage);
	await expect
		.element(page.getByRole('heading', { level: 1, name: 'ページが見つかりません' }))
		.toBeVisible();
	await expect
		.element(page.getByRole('link', { name: 'ホームに戻る' }))
		.toHaveAttribute('href', '/');
	await expect.element(page.getByRole('button', { name: '再読み込み' })).not.toBeInTheDocument();
});

it('WebLAV に接続できなかったときは、理由と再読み込みのボタンを出す', async () => {
	state.status = 503;
	state.error = { message: noResponseMessage() };
	await render(ErrorPage);
	await expect.element(page.getByText(noResponseMessage())).toBeVisible();
	const button = page.getByRole('button', { name: '再読み込み' });
	reloadPage.mockResolvedValue(undefined);
	await button.click();
	expect(reloadPage).toHaveBeenCalledOnce();
	// まだつながらずに画面へ留まったら、もう一度押せる
	await expect.element(button).toBeEnabled();
});
