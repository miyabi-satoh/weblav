import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import FileViewer from './file-viewer.svelte';
import { noResponseMessage } from '#lib/api/errors.ts';
import { fileViewer } from '#lib/file-viewer.svelte.ts';

vi.mock('$app/navigation', () => ({
	beforeNavigate: vi.fn(),
	pushState: vi.fn(),
	replaceState: vi.fn(),
	goto: vi.fn()
}));
const { serverUp, data } = vi.hoisted(() => ({
	serverUp: vi.fn(),
	data: { user: null as { windowSession: boolean } | null }
}));
vi.mock('$app/state', () => ({
	page: { data, state: {}, url: new URL('http://localhost/') }
}));
beforeEach(() => {
	serverUp.mockReturnValue(true);
	const realFetch = window.fetch;
	vi.spyOn(window, 'fetch').mockImplementation((input, init) => {
		if (input !== '/api/v1/health') return realFetch(input, init);
		return serverUp()
			? Promise.resolve(new Response())
			: Promise.reject(new TypeError('Failed to fetch'));
	});
});
afterEach(() => {
	vi.restoreAllMocks();
	fileViewer.open = false;
	data.user = null;
});

it('読めない PDF は新しいタブで開くリンクを表示する', async () => {
	await render(FileViewer);
	const src = 'data:application/pdf;base64,AAAA';
	fileViewer.show(
		[{ type: 'file', file: { src, title: '壊れた PDF', fileName: 'broken.pdf', kind: 'pdf' } }],
		0,
		async () => {}
	);
	await expect.element(page.getByText('このファイルはここでは表示できません。')).toBeVisible();
	// 上部のバーの同じ名前のボタンの後ろに、本文のリンクが並ぶ。
	await expect
		.element(page.getByRole('link', { name: '新しいタブで開く' }).last())
		.toHaveAttribute('href', src);
});

it('サーバーの応答がなくて読めなかったときは、接続を確認してもらう', async () => {
	serverUp.mockReturnValue(false);
	await render(FileViewer);
	fileViewer.show(
		[
			{
				type: 'file',
				file: { src: 'data:image/heic,broken', title: '写真', fileName: 'a.heic', kind: 'image' }
			}
		],
		0,
		async () => {}
	);
	await expect.element(page.getByText(noResponseMessage())).toBeVisible();
});

it('アプリのウィンドウで、再生に要るソフトウェアが無くて動画を再生できないときは、入れ方を案内する', async () => {
	data.user = { windowSession: true };
	vi.spyOn(HTMLMediaElement.prototype, 'canPlayType').mockReturnValue('');
	await render(FileViewer);
	fileViewer.show(
		[
			{
				type: 'file',
				file: { src: 'data:video/mp4,broken', title: '動画', fileName: 'a.mp4', kind: 'video' }
			}
		],
		0,
		async () => {}
	);
	await expect
		.element(page.getByText('再生に必要なソフトウェアが、このコンピューターにありません。'))
		.toBeVisible();
	await expect
		.element(page.getByRole('link', { name: 'インストール方法を見る' }))
		.toHaveAttribute('href', '/help/troubleshooting');
});
