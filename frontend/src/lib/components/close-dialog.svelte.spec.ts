import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import { closeImageViewer, openImageViewer } from '#lib/image-viewer.ts';
import CloseDialog from './close-dialog.svelte';
import '../../routes/layout.css';

const { post } = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { POST: post } }));
afterEach(() => post.mockReset());

/** アプリがウィンドウを閉じる前に送るイベント。返すのは、ページがダイアログを出したか */
function requestClose(detail = { unsaved: false, downloading: false }): boolean {
	return !window.dispatchEvent(new CustomEvent('weblav:close', { cancelable: true, detail }));
}

const dialog = page.getByRole('alertdialog', { name: 'WebLAV を終了しますか？' });
const keep = page.getByRole('button', { name: '実行を続ける' });
const cancel = page.getByRole('button', { name: 'キャンセル' });
const remember = page.getByRole('checkbox', { name: '次回から確認しない' });

it('閉じようとするとダイアログを出し、選んだ答えと次から聞かないかを送って閉じる', async () => {
	post.mockResolvedValue({ response: new Response(null, { status: 204 }) });
	await render(CloseDialog);
	expect(requestClose()).toBe(true);
	await expect.element(dialog).toBeVisible();
	await expect.element(keep).toHaveFocus();

	await remember.click();
	await keep.click();
	await expect.element(dialog).not.toBeInTheDocument();
	expect(post).toHaveBeenLastCalledWith('/api/v1/app/close', {
		body: { quit: false, remember: true }
	});

	// 前に付けたチェックは、次に聞くときに残さない
	requestClose();
	await page.getByRole('button', { name: '終了' }).click();
	await expect.element(dialog).not.toBeInTheDocument();
	expect(post).toHaveBeenLastCalledWith('/api/v1/app/close', {
		body: { quit: true, remember: false }
	});
});

it('キャンセルか Esc では、チェックを付けてあっても答えを送らずに閉じる', async () => {
	await render(CloseDialog);
	for (const dismiss of [() => cancel.click(), () => userEvent.keyboard('{Escape}')]) {
		requestClose();
		await expect.element(remember).not.toBeChecked();
		await remember.click();
		await expect.element(remember).toBeChecked();
		await dismiss();
		await expect.element(dialog).not.toBeInTheDocument();
	}
	expect(post).not.toHaveBeenCalled();
});

it('失うものがあると書き添える', async () => {
	await render(CloseDialog);
	const unsaved = dialog.getByText(/保存していない変更や途中のアップロードは失われます。/);
	const downloading = dialog.getByText('終了すると、途中のダウンロードも止まります。');
	requestClose({ unsaved: false, downloading: true });
	await expect.element(downloading).toBeVisible();
	await expect.element(unsaved).not.toBeInTheDocument();

	requestClose({ unsaved: true, downloading: false });
	await expect.element(unsaved).toBeVisible();
	await expect.element(downloading).not.toBeInTheDocument();
});

it('画像を見ている間も手前に出し、Esc でやめると画像に戻る', async () => {
	const src =
		'data:image/svg+xml,%3Csvg xmlns="http://www.w3.org/2000/svg" width="200" height="100"/%3E';
	await render(CloseDialog);
	await openImageViewer(
		[{ type: 'image', image: { src, thumbnailSrc: src, width: 200, height: 100, title: 'a' } }],
		0,
		new AbortController().signal,
		{ animate: false, onLeave: () => {} }
	);
	try {
		requestClose();
		await expect.element(keep).toHaveFocus();
		// 後ろに隠れていると、画像のビューアーに遮られて押せない
		await remember.click();
		// ダイアログの外を押すと、開いたままフォーカスだけが外れる。そのときの Esc も、ビューアーには渡さない
		const overlay = document.querySelector('[data-slot="alert-dialog-overlay"]')!;
		await userEvent.click(overlay, { position: { x: 5, y: 5 } });
		await expect.element(dialog).toBeVisible();
		await userEvent.keyboard('{Escape}');
		await expect.element(dialog).not.toBeInTheDocument();
		expect(document.querySelector('.pswp')).not.toBeNull();
	} finally {
		closeImageViewer();
		await expect.poll(() => document.querySelector('.pswp')).toBeNull();
	}
});
