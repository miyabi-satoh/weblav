import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import SettingsPage from './+page.svelte';

vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn(), refreshAll: vi.fn() }));
const { get, put, user } = vi.hoisted(() => ({
	get: vi.fn(),
	put: vi.fn(),
	user: { role: 'admin' } as { role: string; movedPort?: { configured: number; actual: number } }
}));
vi.mock('$app/state', () => ({
	page: { url: new URL('http://localhost/admin/settings'), data: { user } }
}));
const success = vi.hoisted(() => vi.fn());
vi.mock('svelte-sonner', () => ({ toast: { success } }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, PUT: put } }));
afterEach(() => {
	get.mockReset();
	put.mockReset();
	success.mockReset();
	delete user.movedPort;
});
const serverValue = { port: 8370, uploadMaxSizeMb: null, sessionExpiryDays: 30 };
const data = {
	settings: { siteName: '', homeHeading: '' },
	passwordPolicy: null,
	serverSettings: {
		saved: serverValue,
		runningPort: serverValue.port,
		defaults: serverValue
	},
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

it('保存ボタンは、その区画の値を変えるまで押せない', async () => {
	const withPolicy = {
		...data,
		passwordPolicy: { passwordMinLength: 8, defaultPasswordMinLength: 8 }
	};
	await render(SettingsPage, { params: {}, data: withPolicy as never });
	const save = (section: string) =>
		page
			.getByRole('form', { name: section, exact: true })
			.getByRole('button', { name: '保存', exact: true });
	const sections = ['ホームの表示', 'パスワード', 'サーバー'];
	for (const section of sections) await expect.element(save(section)).toBeDisabled();

	const input = page.getByLabelText('サイト名');
	await userEvent.fill(input, '田中家');
	await expect.element(save('ホームの表示')).toBeEnabled();
	await expect.element(save('サーバー')).toBeDisabled();
	await userEvent.fill(input, '');
	await expect.element(save('ホームの表示')).toBeDisabled();

	// 欄を空にしたときは、押すと何を入れればよいかが出るよう、押せるままにする。
	for (const [id, section] of [
		['password-min-length', 'パスワード'],
		['server-port', 'サーバー']
	]) {
		await userEvent.fill(page.elementLocator(document.getElementById(id) as HTMLElement), '');
		await expect.element(save(section)).toBeEnabled();
	}
});

it('保存の応答を待つ間に打った値は、保存された値に戻す', async () => {
	let respond: (value: unknown) => void = () => {};
	put.mockReturnValue(new Promise((resolve) => (respond = resolve)));
	await render(SettingsPage, { params: {}, data: data as never });
	const input = page.elementLocator(document.getElementById('server-port') as HTMLElement);
	const save = page
		.getByRole('form', { name: 'サーバー', exact: true })
		.getByRole('button', { name: '保存', exact: true });
	await userEvent.fill(input, '8371');
	await save.click();
	await expect.poll(() => put.mock.calls.length).toBe(1);
	await userEvent.fill(input, '8372');
	respond({
		data: { ...data.serverSettings, saved: { ...serverValue, port: 8371 } },
		response: new Response(null, { status: 200 })
	});

	// 打った値を残すと、保存していないのに「保存」を押せない。
	await expect.element(input).toHaveValue('8371');
	await expect.element(save).toBeDisabled();
	await expect.poll(() => success.mock.calls.length).toBe(1);
});

it('表示しない名前のパターンはダイアログの保存で送り、保存された値を区画に出す', async () => {
	put.mockResolvedValue({
		data: { ...data.hiddenSettings, patterns: '*.saved' },
		response: new Response(null, { status: 200 })
	});
	await render(SettingsPage, { params: {}, data: data as never });
	await page.getByRole('button', { name: '編集... 名前のパターン' }).click();
	const dialog = page.getByRole('dialog');
	await userEvent.fill(dialog.getByRole('textbox'), ' *.old ');
	await dialog.getByRole('button', { name: '保存', exact: true }).click();
	await expect.element(dialog).not.toBeInTheDocument();
	await expect.element(page.getByText('*.saved')).toBeVisible();
	expect(put).toHaveBeenCalledExactlyOnceWith('/api/v1/admin/hidden-settings', {
		body: { patterns: ' *.old ' }
	});
});

it('隠し属性のスイッチは切り替えたらすぐ送り、失敗したら元の向きに戻す', async () => {
	const hiddenSettings = {
		...data.hiddenSettings,
		windowsHidden: true,
		hiddenAttributeOs: 'windows'
	};
	await render(SettingsPage, { params: {}, data: { ...data, hiddenSettings } as never });
	const toggle = page.getByRole('switch', { name: 'Windows の隠しファイル' });

	put.mockResolvedValueOnce({
		data: { ...hiddenSettings, windowsHidden: false },
		response: new Response(null, { status: 200 })
	});
	await toggle.click();
	await expect.element(toggle).not.toBeChecked();
	expect(put).toHaveBeenLastCalledWith('/api/v1/admin/hidden-settings', {
		body: { windowsHidden: false }
	});

	put.mockResolvedValueOnce({
		error: { error: { code: 'internal_error', message: '' } },
		response: new Response(null, { status: 500 })
	});
	await toggle.click();
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	await page.getByRole('alertdialog').getByRole('button').click();
	await expect.element(toggle).toBeEnabled();
	await expect.element(toggle).not.toBeChecked();
});

it('ずらして起動したポートは、帯が知らせているウィンドウでは欄の下に重ねて書かない', async () => {
	const moved = { ...data, serverSettings: { ...data.serverSettings, runningPort: 8371 } };
	const note = page.getByText('現在は 8371 で動作しています。');
	const other = await render(SettingsPage, { params: {}, data: moved as never });
	await expect.element(note).toBeVisible();
	await other.unmount();

	user.movedPort = { configured: 8370, actual: 8371 };
	await render(SettingsPage, { params: {}, data: moved as never });
	await expect.element(note).not.toBeInTheDocument();
});
