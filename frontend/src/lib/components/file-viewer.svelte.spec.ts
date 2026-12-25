import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import FileViewer from './file-viewer.svelte';
import { fileViewer } from '#lib/file-viewer.svelte.ts';

vi.mock('$app/navigation', () => ({
	beforeNavigate: vi.fn(),
	pushState: vi.fn(),
	replaceState: vi.fn(),
	goto: vi.fn()
}));
vi.mock('$app/state', () => ({
	page: { data: { user: null }, state: {}, url: new URL('http://localhost/') }
}));
afterEach(() => {
	fileViewer.open = false;
});

it('読めない PDF は新しいタブで開くリンクを表示する', async () => {
	await render(FileViewer);
	const src = 'data:application/pdf;base64,AAAA';
	fileViewer.show(
		[{ type: 'file', file: { src, title: '壊れた PDF', fileName: 'broken.pdf', kind: 'pdf' } }],
		0,
		async () => {}
	);
	// PDF の部品 (pdf.js) を初めて読み込むので、機械が混んでいると既定の1秒では足りない。
	await expect
		.element(page.getByText('このファイルはここでは表示できません。'), { timeout: 10_000 })
		.toBeVisible();
	// 上部のバーの同じ名前のボタンの後ろに、本文のリンクが並ぶ。
	await expect
		.element(page.getByRole('link', { name: '新しいタブで開く' }).last())
		.toHaveAttribute('href', src);
});
