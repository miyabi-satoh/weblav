import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ShareButton from './share-button.svelte';
import { ok } from '#lib/spec-support.ts';
import * as m from '#lib/paraglide/messages.js';

const { get, writeText, state } = vi.hoisted(() => ({
	get: vi.fn(),
	writeText: vi.fn(),
	state: { url: new URL('http://server.local:8370/groups/3?x=1') }
}));
vi.mock('$app/state', () => ({ page: state }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get } }));

function connection(port: number, previousPorts: number[]) {
	return ok({
		onAllInterfaces: true,
		port,
		previousPorts,
		mdnsHostname: 'server.local',
		lanAddresses: ['192.168.1.2']
	});
}

// ビューアーは履歴だけを書き換えるので、`page.url` は変わらない。アドレス欄のほうを共有する。
const original = location.href;
const pageUrl = state.url;
const trigger = page.getByRole('button', { name: 'このページを共有' });

/** 渡せるアドレスが1つもないときの答え。 */
function noAddress(onAllInterfaces: boolean) {
	return ok({
		onAllInterfaces,
		port: 8370,
		previousPorts: [],
		mdnsHostname: null,
		lanAddresses: []
	});
}

async function openQr() {
	history.replaceState(history.state, '', '/groups/3?x=1&preview=a.pdf');
	get.mockResolvedValue(connection(8370, []));
	writeText.mockResolvedValue(undefined);
	Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
	await render(ShareButton);
	await openQrMenu();
}

async function openQrMenu() {
	await trigger.click();
	await page.getByRole('menuitem', { name: 'QR コードを表示...' }).click();
}
afterEach(() => {
	history.replaceState(history.state, '', original);
	state.url = pageUrl;
	get.mockReset();
	writeText.mockReset();
	localStorage.removeItem('weblav:share-host');
	delete (navigator as { clipboard?: unknown }).clipboard;
});

it('QR の画面からページのアドレスをコピーする', async () => {
	await openQr();
	await page.getByRole('button', { name: 'コピー' }).click();
	await expect.poll(() => writeText.mock.calls.length).toBe(1);
	expect(writeText).toHaveBeenCalledWith('http://server.local:8370/groups/3?x=1&preview=a.pdf');
});

it('選んだ IP アドレスでページのアドレスをコピーする', async () => {
	await openQr();
	await page.getByRole('combobox', { name: /^共有するアドレス: / }).click();
	await page.getByRole('option', { name: '192.168.1.2:8370' }).click();
	await page.getByRole('button', { name: 'コピー' }).click();
	await expect.poll(() => writeText.mock.calls.length).toBe(1);
	expect(writeText).toHaveBeenCalledWith('http://192.168.1.2:8370/groups/3?x=1&preview=a.pdf');
});

it('開き直すと、ページを開いた後に変わったポートのアドレスになる', async () => {
	await openQr();
	await expect
		.element(page.getByText('http://server.local:8370/groups/3?x=1&preview=a.pdf'))
		.toBeVisible();
	await userEvent.keyboard('{Escape}');
	await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();
	get.mockResolvedValue(connection(8390, [8370]));
	await openQrMenu();
	await expect
		.element(page.getByText('http://server.local:8390/groups/3?x=1&preview=a.pdf'))
		.toBeVisible();
});

it('ほかの端末から開けない設定で、渡せるアドレスがなければ、アイコンを出さない', async () => {
	state.url = new URL('http://localhost:8370/');
	get.mockResolvedValue(noAddress(false));
	await render(ShareButton);
	await expect.element(trigger).not.toBeInTheDocument();
});

it('名前も LAN のアドレスもないだけなら、アイコンを残して理由を出す', async () => {
	state.url = new URL('http://localhost:8370/');
	get.mockResolvedValue(noAddress(true));
	await render(ShareButton);
	await openQrMenu();
	await expect.element(page.getByText(m.share_unavailable())).toBeVisible();
});

it('渡せるアドレスで開いたページでは、設定を聞かずにアイコンを出す', async () => {
	state.url = new URL('https://weblav.school.example/');
	get.mockResolvedValue(noAddress(false));
	await render(ShareButton);
	await expect.element(trigger).toBeVisible();
	expect(get).not.toHaveBeenCalled();
});
