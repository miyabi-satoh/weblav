import { tick } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ComputerSection from './computer-section.svelte';

const { get, patch } = vi.hoisted(() => ({ get: vi.fn(), patch: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, PATCH: patch } }));
afterEach(() => {
	get.mockReset();
	patch.mockReset();
});

const settings = {
	os: 'linux',
	loginItem: 'off',
	menuLanguage: 'system'
} as const;
const answer = (data: object) => ({ data, response: new Response(null, { status: 200 }) });
const loginItem = page.getByRole('switch', { name: 'ログイン時に起動' });
const menuLanguage = page.getByRole('combobox', { name: /^メニューの表示言語/ });

it('変えた項目だけをすぐ送り、返ってきた実際の状態を出す', async () => {
	await render(ComputerSection, { initial: settings });
	patch.mockResolvedValueOnce(answer({ ...settings, loginItem: 'on' }));
	await loginItem.click();
	await expect.element(loginItem).toBeChecked();
	expect(patch).toHaveBeenLastCalledWith('/api/v1/app/settings', { body: { loginItem: true } });

	patch.mockResolvedValueOnce(answer({ ...settings, loginItem: 'on', menuLanguage: 'en' }));
	await menuLanguage.click();
	await page.getByRole('option', { name: 'English' }).click();
	await expect.element(menuLanguage).toHaveTextContent('English');
	expect(patch).toHaveBeenLastCalledWith('/api/v1/app/settings', { body: { menuLanguage: 'en' } });
});

it('OS が受け付けなければ、スイッチは元のまま残る', async () => {
	await render(ComputerSection, { initial: settings });
	patch.mockResolvedValueOnce(answer(settings));
	await loginItem.click();
	await expect.poll(() => patch.mock.calls.length).toBe(1);
	await expect.element(loginItem).toBeEnabled();
	await expect.element(loginItem).not.toBeChecked();
});

it('トレイで変えられると、取り直して合わせる', async () => {
	get.mockResolvedValue(answer({ ...settings, loginItem: 'on' }));
	await render(ComputerSection, { initial: settings });
	get.mockClear();
	window.dispatchEvent(new Event('weblav:settings-changed'));
	expect(get).toHaveBeenCalledTimes(1);
	await expect.element(loginItem).toBeChecked();
});

it('続けて取り直したとき、先に始めた取り直しの応答が後から届いても、新しい状態のまま残る', async () => {
	await render(ComputerSection, { initial: settings });
	const first = Promise.withResolvers<ReturnType<typeof answer>>();
	get.mockReset();
	get.mockReturnValueOnce(first.promise);
	get.mockResolvedValueOnce(answer({ ...settings, loginItem: 'on' }));
	window.dispatchEvent(new Event('weblav:settings-changed'));
	window.dispatchEvent(new Event('weblav:settings-changed'));
	expect(get).toHaveBeenCalledTimes(2);
	await expect.element(loginItem).toBeChecked();

	first.resolve(answer(settings));
	// 応答を受け取った側の続きと、画面の書き換えが終わるまで待つ。
	await new Promise((resolve) => setTimeout(resolve));
	await tick();
	await expect.element(loginItem).toBeChecked();
});

it('Windows の設定で止められていると、押せない理由を出す', async () => {
	await render(ComputerSection, {
		initial: { ...settings, os: 'windows', loginItem: 'off_locked' }
	});
	await expect.element(page.getByRole('switch', { name: 'サインイン時に起動' })).toBeDisabled();
	await expect.element(page.getByText(/^Windows の設定で止められているため/)).toBeVisible();
});

it('macOS の許可を待っていると、システム設定を開くボタンを出す', async () => {
	await render(ComputerSection, {
		initial: { ...settings, os: 'macos', loginItem: 'needs_approval' }
	});
	patch.mockResolvedValueOnce(answer({ ...settings, os: 'macos', loginItem: 'needs_approval' }));
	await page.getByRole('button', { name: 'システム設定を開く' }).click();
	expect(patch).toHaveBeenCalledWith('/api/v1/app/settings', { body: { loginItem: true } });
});

it('対応していない環境では「ログイン時に起動」を出さない', async () => {
	await render(ComputerSection, { initial: { ...settings, loginItem: null } });
	await expect.element(menuLanguage).toBeVisible();
	await expect.element(loginItem).not.toBeInTheDocument();
});
