import { createRawSnippet } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import RootLayout from './+layout.svelte';

const { goto, refreshAll, state } = vi.hoisted(() => ({
	goto: vi.fn(),
	refreshAll: vi.fn(),
	state: {
		url: new URL('http://localhost/'),
		route: { id: '/' },
		params: {},
		state: {},
		error: null,
		data: { user: null } as { user: object | null }
	}
}));
vi.mock('$app/navigation', () => ({
	goto,
	refreshAll,
	beforeNavigate: vi.fn(),
	afterNavigate: vi.fn(),
	pushState: vi.fn(),
	replaceState: vi.fn()
}));
vi.mock('$app/state', () => ({ page: state, navigating: { to: null } }));
// ログインしていると、続いている処理を取りに行く。手元で動いている WebLAV に届かないようにする。
vi.mock('#lib/api/client.ts', () => ({
	client: { GET: vi.fn().mockResolvedValue({ data: [], response: new Response() }) }
}));
const children = createRawSnippet(() => ({ render: () => '<p>本文</p>' }));
afterEach(() => {
	document.cookie = 'WEBLAV_LOCALE=; Max-Age=0; path=/';
	document.documentElement.lang = 'en';
	goto.mockReset();
	refreshAll.mockReset();
	state.url = new URL('http://localhost/');
	state.data = { user: null };
});

it('error クエリの理由を知らせてクエリを取り除く', async () => {
	state.url = new URL('http://localhost/?error=not_found&keep=1');
	await render(RootLayout, { children });
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	await expect.poll(() => goto.mock.calls.length).toBe(1);
	expect(goto.mock.calls[0][0].search).toBe('?keep=1');
	expect(goto.mock.calls[0][1]).toEqual({ replace: true, reset: false });
});

it('設定のポートを使えずに起動していると、ヘッダーの下に実行中のポートを知らせる', async () => {
	state.data = {
		user: {
			username: 'owner',
			role: 'admin',
			isOwner: true,
			windowSession: true,
			movedPort: { configured: 8370, actual: 8371 }
		}
	};
	await render(RootLayout, { children });
	await expect
		.element(page.getByText('ポート 8370 を使えないため、8371 で実行中です。'))
		.toBeVisible();
	// アプリから、設定が変わったと知らされたとき (src/tray/window_set.rs)
	window.dispatchEvent(new Event('weblav:settings-changed'));
	expect(refreshAll).toHaveBeenCalledOnce();
});

it('アプリからダウンロードの始まりと終わりが届くと、1つの知らせで伝える', async () => {
	await render(RootLayout, { children });
	// src/tray/window_set.rs の announce_download が送る形
	const announce = (state: string) =>
		window.dispatchEvent(
			new CustomEvent('weblav:download', { detail: { state, name: 'archive.zip' } })
		);
	announce('started');
	await expect.element(page.getByText('「archive.zip」のダウンロードを始めました。')).toBeVisible();
	announce('finished');
	await expect.element(page.getByText('「archive.zip」をダウンロードしました。')).toBeVisible();
	await expect
		.element(page.getByText('「archive.zip」のダウンロードを始めました。'))
		.not.toBeInTheDocument();
});

it('表示言語の cookie がなければ日本語のブラウザー言語を html に反映する', async () => {
	document.cookie = 'WEBLAV_LOCALE=; Max-Age=0; path=/';
	await render(RootLayout, { children });
	await expect.poll(() => document.documentElement.lang).toBe('ja');
});

it('英語の表示言語 cookie があれば html に英語を反映する', async () => {
	document.cookie = 'WEBLAV_LOCALE=en; path=/';
	await render(RootLayout, { children });
	await expect.poll(() => document.documentElement.lang).toBe('en');
});

it('受ける場所の外に落としたファイルをブラウザーに開かせず、文字のドラッグには触らない', async () => {
	await render(RootLayout, { children });
	for (const { types, refused } of [
		{ types: ['Files'], refused: true },
		{ types: ['text/plain'], refused: false }
	]) {
		const event = new Event('drop', { bubbles: true, cancelable: true });
		Object.defineProperty(event, 'dataTransfer', { value: { types, dropEffect: 'copy' } });
		document.body.dispatchEvent(event);
		expect(event.defaultPrevented).toBe(refused);
	}
});
