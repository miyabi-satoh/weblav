import { createRawSnippet } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ContentLayout from './+layout.svelte';
import '../../layout.css';

vi.mock('$app/state', () => ({
	page: { data: { user: { id: 1, role: 'admin' } }, url: new URL('http://localhost/contents/5') }
}));
vi.mock('$app/navigation', () => ({ goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('#lib/archive-scan.ts', () => ({
	waitForRunningScan: vi.fn().mockResolvedValue(false),
	cancelScan: vi.fn(),
	rescanArchive: vi.fn()
}));
const children = createRawSnippet(() => ({ render: () => '<p>設定</p>' }));
let originalViewport: { width: number; height: number } | undefined;
afterEach(async () => {
	if (originalViewport) await page.viewport(originalViewport.width, originalViewport.height);
	originalViewport = undefined;
});

it('閲覧画面で開くリンクはコンテンツが並ぶ親を指す', async () => {
	originalViewport = { width: window.innerWidth, height: window.innerHeight };
	await page.viewport(390, 844);
	const content = {
		id: 5,
		title: '教材',
		type: 'group',
		parentId: null,
		visibility: 'public',
		createdBy: 1,
		listView: false
	};
	await render(ContentLayout, {
		params: { id: '5' },
		data: { content, contents: [content], contentId: 5 } as never,
		children
	});
	await page.getByRole('button', { name: '教材 の操作' }).click();
	await expect
		.element(page.getByRole('menuitem', { name: '閲覧画面で開く' }))
		.toHaveAttribute('href', '/');
});

it('一覧の表示を使うときだけ分類・ファイル・対象外のタブを出す', async () => {
	const content = {
		id: 5,
		title: '教材',
		type: 'folder',
		parentId: null,
		visibility: 'public',
		createdBy: 1,
		listView: false
	};
	const result = await render(ContentLayout, {
		params: { id: '5' },
		data: { content, contents: [content], contentId: 5 } as never,
		children
	});
	for (const name of ['分類', 'ファイル', '対象外'])
		expect(page.getByRole('link', { name, exact: true }).elements()).toHaveLength(0);
	await result.rerender({
		params: { id: '5' },
		data: { content: { ...content, listView: true }, contents: [content], contentId: 5 } as never,
		children
	});
	for (const name of ['分類', 'ファイル', '対象外'])
		await expect.element(page.getByRole('link', { name, exact: true })).toBeVisible();
});
