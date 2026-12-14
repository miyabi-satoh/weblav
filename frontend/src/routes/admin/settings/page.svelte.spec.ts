import { expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import SettingsPage from './+page.svelte';

vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('$app/state', () => ({
	page: { url: new URL('http://localhost/admin/settings'), data: { user: { role: 'admin' } } }
}));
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
