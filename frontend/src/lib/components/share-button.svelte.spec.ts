import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ShareButton from './share-button.svelte';

const { get, writeText } = vi.hoisted(() => ({ get: vi.fn(), writeText: vi.fn() }));
vi.mock('$app/state', () => ({ page: { url: new URL('http://server.local:8370/groups/3?x=1') } }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get } }));

function connection(port: number, previousPorts: number[]) {
	return {
		data: {
			onAllInterfaces: true,
			port,
			previousPorts,
			mdnsHostname: 'server.local',
			lanAddresses: ['192.168.1.2']
		},
		response: new Response(null, { status: 200 })
	};
}

// ビューアーは履歴だけを書き換えるので、`page.url` は変わらない。アドレス欄のほうを共有する。
const original = location.href;

async function openQr() {
	history.replaceState(history.state, '', '/groups/3?x=1&preview=a.pdf');
	get.mockResolvedValue(connection(8370, []));
	writeText.mockResolvedValue(undefined);
	Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
	await render(ShareButton);
	await openQrMenu();
}

async function openQrMenu() {
	await page.getByRole('button', { name: 'このページを共有' }).click();
	await page.getByRole('menuitem', { name: 'QR コードを表示...' }).click();
}
afterEach(() => {
	history.replaceState(history.state, '', original);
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
