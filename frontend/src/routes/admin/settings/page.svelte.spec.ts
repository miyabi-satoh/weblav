import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import SettingsPage from './+page.svelte';

vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn(), refreshAll: vi.fn() }));
const { user } = vi.hoisted(() => ({
	user: { role: 'admin' } as { role: string; movedPort?: { configured: number; actual: number } }
}));
vi.mock('$app/state', () => ({
	page: { url: new URL('http://localhost/admin/settings'), data: { user } }
}));
afterEach(() => {
	delete user.movedPort;
});
const serverValue = { port: 8370, uploadMaxSizeMb: null, sessionExpiryDays: 30 };
const data = {
	settings: { siteName: '', homeHeading: '' },
	passwordPolicy: null,
	serverSettings: { saved: serverValue, running: serverValue, defaults: serverValue },
	hiddenSettings: { patterns: '*.tmp', defaultPatterns: '*.bak', windowsHidden: null },
	logSettings: null
};

it('サーバー設定を既定から変えると戻す操作が現れ値とフォーカスを戻す', async () => {
	await render(SettingsPage, { params: {}, data: data as never });
	const input = page.elementLocator(document.getElementById('server-port') as HTMLElement);
	await userEvent.fill(input, '8371');
	const reset = page.getByRole('button', { name: '既定値に戻す: ポート' });
	await expect.element(reset).toBeVisible();
	await reset.click();
	await expect.element(input).toHaveValue('8370');
	await expect.element(input).toHaveFocus();
});

it('表示しない名前のパターンを既定に戻すと編集ボタンにフォーカスを戻す', async () => {
	await render(SettingsPage, { params: {}, data: data as never });
	await page.getByRole('button', { name: '既定値に戻す: 名前のパターン' }).click();
	await expect
		.element(page.elementLocator(document.getElementById('hidden-patterns-edit') as HTMLElement))
		.toHaveFocus();
});

it('ずらして起動したポートは、帯が知らせているウィンドウでは欄の下に重ねて書かない', async () => {
	const running = { ...serverValue, port: 8371 };
	const moved = { ...data, serverSettings: { ...data.serverSettings, running } };
	const note = page.getByText('現在は 8371 で動作しています。');
	const other = await render(SettingsPage, { params: {}, data: moved as never });
	await expect.element(note).toBeVisible();
	await other.unmount();

	user.movedPort = { configured: 8370, actual: 8371 };
	const own = await render(SettingsPage, { params: {}, data: moved as never });
	await expect.element(note).not.toBeInTheDocument();
	await own.unmount();

	// 別のポートを保存した後は、次の起動から変わることを伝える。
	const saved = { ...serverValue, port: 9000 };
	const changed = { ...data, serverSettings: { ...data.serverSettings, saved, running } };
	await render(SettingsPage, { params: {}, data: changed as never });
	await expect.element(note).toBeVisible();
});
