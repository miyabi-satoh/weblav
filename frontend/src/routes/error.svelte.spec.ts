import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ErrorPage from './+error.svelte';

vi.mock('$app/state', () => ({ page: { status: 404, error: { message: 'Not Found' } } }));

it('404 では見出しとホームへのリンクを表示する', async () => {
	await render(ErrorPage);
	await expect
		.element(page.getByRole('heading', { level: 1, name: 'ページが見つかりません' }))
		.toBeVisible();
	await expect
		.element(page.getByRole('link', { name: 'ホームに戻る' }))
		.toHaveAttribute('href', '/');
});
