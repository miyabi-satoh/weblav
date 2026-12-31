import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import { beforeNavigate, goto } from '$app/navigation';
import SettingsPage from './+page.svelte';
import { backupRestoring } from '#lib/backup-restoring.ts';
import { failure, field, navigateAway, ok } from '#lib/spec-support.ts';

vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn(), refreshAll: vi.fn() }));
const { get, post, put, user } = vi.hoisted(() => ({
	get: vi.fn(),
	post: vi.fn(),
	put: vi.fn(),
	user: { role: 'admin' } as {
		role: string;
		windowSession?: boolean;
		movedPort?: { configured: number; actual: number };
	}
}));
vi.mock('$app/state', () => ({
	page: { url: new URL('http://localhost/admin/settings'), data: { user } }
}));
const success = vi.hoisted(() => vi.fn());
vi.mock('svelte-sonner', () => ({ toast: { success } }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, POST: post, PUT: put } }));
afterEach(() => {
	get.mockReset();
	post.mockReset();
	put.mockReset();
	sessionStorage.clear();
	vi.mocked(goto).mockReset();
	vi.mocked(beforeNavigate).mockReset();
	success.mockReset();
	delete user.movedPort;
	delete user.windowSession;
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
	const input = field('server-port');
	await userEvent.fill(input, '8371');
	const reset = page.getByRole('button', { name: '既定値に戻す: ポート' });
	await expect.element(reset).toBeVisible();
	await reset.click();
	await expect.element(input).toHaveValue('8370');
	await expect.element(input).toHaveFocus();
});

it('復元の前に新しいアドレスを示し、戻せなかった設定は、ログインへ移る前に知らせる', async () => {
	user.windowSession = true;
	get.mockResolvedValue(
		ok({
			mdnsHostname: 'teacher-pc.local',
			onAllInterfaces: true,
			port: 8370,
			previousPorts: [],
			lanAddresses: []
		})
	);
	post.mockImplementation(async (path: string) =>
		path.endsWith('/stage')
			? ok({ id: 'a', createdAt: 1_798_000_000, appVersion: '1.1.0', newPort: 3100 })
			: ok({ unusablePort: null, settingsFailed: true })
	);
	const inWindow = {
		...data,
		isComputer: true,
		computerSettings: { os: 'macos', loginItem: 'off', menuLanguage: 'ja' }
	};
	const { container, unmount } = await render(SettingsPage, {
		params: {},
		data: inWindow as never
	});
	const input = container.querySelector('input[type="file"]') as HTMLInputElement;
	await userEvent.upload(page.elementLocator(input), new File(['zip'], 'backup.zip'));
	await expect
		.element(page.getByText('http://teacher-pc.local:3100/', { exact: false }))
		.toBeVisible();
	await page.getByRole('button', { name: '復元', exact: true }).click();

	const notice = page.getByRole('alertdialog', { name: '一部の設定を復元できませんでした' });
	await expect
		.element(notice.getByText('ポートなどの設定は、サイト設定で確認してください', { exact: false }))
		.toBeVisible();
	expect(goto).not.toHaveBeenCalled();
	// 案内を読む前に離れさせない。
	expect(navigateAway(vi.mocked(beforeNavigate))).toHaveBeenCalledOnce();
	// 復元で設定が変わった知らせやフォーカスが届いても、消えたセッションで取り直さない。
	get.mockClear();
	window.dispatchEvent(new Event('weblav:settings-changed'));
	window.dispatchEvent(new Event('focus'));
	expect(get).not.toHaveBeenCalled();
	await notice.getByRole('button', { name: '閉じる' }).click();
	await expect.poll(() => vi.mocked(goto).mock.calls.length).toBe(1);
	// ウィンドウはページごと読み込み直すので、知らせは読み込み直した後に出す。
	expect(success).not.toHaveBeenCalled();
	expect(Object.values(sessionStorage)).toEqual(['バックアップから復元しました。']);
	await unmount();
	expect(backupRestoring.active).toBe(false);
});

it('サイト設定では保存できないポートは、復元しなかったことを知らせる', async () => {
	post.mockImplementation(async (path: string) =>
		path.endsWith('/stage')
			? ok({ id: 'a', createdAt: 1_798_000_000, appVersion: '1.1.0', newPort: null })
			: ok({ unusablePort: 6000, settingsFailed: false })
	);
	const { container } = await render(SettingsPage, { params: {}, data: data as never });
	const input = container.querySelector('input[type="file"]') as HTMLInputElement;
	await userEvent.upload(page.elementLocator(input), new File(['zip'], 'backup.zip'));
	await page.getByRole('button', { name: '復元', exact: true }).click();
	const notice = page.getByRole('alertdialog', { name: '一部の設定を復元できませんでした' });
	await expect
		.element(notice.getByText('ポート 6000 は使えないため', { exact: false }))
		.toBeVisible();
});

it('復元に失敗したら、設定が変わった知らせで取り直す状態に戻る', async () => {
	post.mockImplementation(async (path: string) =>
		path.endsWith('/stage')
			? ok({ id: 'a', createdAt: 1_798_000_000, appVersion: '1.1.0', newPort: null })
			: failure(409, 'conflict')
	);
	const { container } = await render(SettingsPage, { params: {}, data: data as never });
	const input = container.querySelector('input[type="file"]') as HTMLInputElement;
	await userEvent.upload(page.elementLocator(input), new File(['zip'], 'backup.zip'));
	await page.getByRole('button', { name: '復元', exact: true }).click();
	await expect
		.element(page.getByText('ライブラリをスキャンしているため', { exact: false }))
		.toBeVisible();
	expect(backupRestoring.active).toBe(false);
	expect(navigateAway(vi.mocked(beforeNavigate))).not.toHaveBeenCalled();
});

it('復元のときにログインが切れていたら、ログインへの移動を続ける', async () => {
	const login = new URL('http://localhost/login');
	post.mockImplementation(async (path: string) => {
		if (path.endsWith('/stage')) {
			return ok({ id: 'a', createdAt: 1_798_000_000, appVersion: '1.1.0', newPort: null });
		}
		// client が、応答を返す前にログインへ送る。
		navigateAway(vi.mocked(beforeNavigate), login);
		return failure(401, 'unauthorized');
	});
	const { container } = await render(SettingsPage, { params: {}, data: data as never });
	const input = container.querySelector('input[type="file"]') as HTMLInputElement;
	await userEvent.upload(page.elementLocator(input), new File(['zip'], 'backup.zip'));
	await page.getByRole('button', { name: '復元', exact: true }).click();
	await expect.poll(() => vi.mocked(goto).mock.calls.length).toBe(1);
	expect(goto).toHaveBeenCalledWith(login);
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
		await userEvent.fill(field(id), '');
		await expect.element(save(section)).toBeEnabled();
	}
});

it('保存の応答を待つ間に打った値は、保存された値に戻す', async () => {
	let respond: (value: unknown) => void = () => {};
	put.mockReturnValue(new Promise((resolve) => (respond = resolve)));
	await render(SettingsPage, { params: {}, data: data as never });
	const input = field('server-port');
	const save = page
		.getByRole('form', { name: 'サーバー', exact: true })
		.getByRole('button', { name: '保存', exact: true });
	await userEvent.fill(input, '8371');
	await save.click();
	await expect.poll(() => put.mock.calls.length).toBe(1);
	await userEvent.fill(input, '8372');
	respond(ok({ ...data.serverSettings, saved: { ...serverValue, port: 8371 } }));

	// 打った値を残すと、保存していないのに「保存」を押せない。
	await expect.element(input).toHaveValue('8371');
	await expect.element(save).toBeDisabled();
	await expect.poll(() => success.mock.calls.length).toBe(1);
});

it('表示しない名前のパターンはダイアログの保存で送り、保存された値を区画に出す', async () => {
	put.mockResolvedValue(ok({ ...data.hiddenSettings, patterns: '*.saved' }));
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

	put.mockResolvedValueOnce(ok({ ...hiddenSettings, windowsHidden: false }));
	await toggle.click();
	await expect.element(toggle).not.toBeChecked();
	expect(put).toHaveBeenLastCalledWith('/api/v1/admin/hidden-settings', {
		body: { windowsHidden: false }
	});

	put.mockResolvedValueOnce(failure(500, 'internal_error'));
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
