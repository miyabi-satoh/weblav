import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import OperationsPage from './+page.svelte';

vi.mock('$app/navigation', () => ({ goto: vi.fn(), refreshAll: vi.fn() }));

it('まとめて操作したものは先頭だけを並べ、残りを開いて閉じられる', async () => {
	const operation = {
		id: 1,
		at: '2026-10-31T00:00:00Z',
		category: 'shares',
		op: 'delete',
		paths: Array.from({ length: 1012 }, (_, index) => `写真-${index + 1}.jpg`),
		result: 'succeeded',
		shareId: 1,
		shareName: '教材',
		username: 'taro'
	};
	const data = { operations: { items: [operation], nextBefore: null }, users: [], filters: {} };
	await render(OperationsPage, { params: {}, data: data as never });

	// 狭い幅と広い幅の一覧のどちらにも出る。片方だけを見る。
	const last = page.getByText(/写真-1012\.jpg/).first();
	await expect.element(page.getByText(/写真-10\.jpg/).first()).toBeInTheDocument();
	await expect.element(last).not.toBeInTheDocument();
	await page.getByRole('button', { name: 'ほか 1,002\u00a0件を表示' }).first().click();
	await expect.element(last).toBeInTheDocument();
	await page.getByRole('button', { name: '表示を減らす' }).first().click();
	await expect.element(last).not.toBeInTheDocument();
});
