// アプリのウィンドウ (src/tray/app_window/)。中のページはアクセシビリティで読み、キーは本物の入力で押す
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {
	HOME,
	KEY,
	activeWindow,
	appWindows,
	fileExists,
	onGnome,
	openedUrls,
	platform,
	pressKeys,
	pressMenuItem,
	sleep,
	switchWindow,
	typeText,
	waitDialog,
	waitFor,
	weblavPids
} from '../lib/linux.mjs';
import { elements, focus, hasElement, press, waitElement } from '../lib/linux-web.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { TRAY_LABELS } from '../lib/tray-labels.mjs';

const tray = TRAY_LABELS.ja;
const USER_MENU = { role: 'combo box', name: os.userInfo().username };
// ページは英語で出る (WebKitGTK は setlocale で決まる言語を使い、VM に日本語のロケールが無い)。窓とメニューは `LANG` で日本語になる
const SITE_NAME = { role: 'entry', name: 'Site name' };

const { scenario } = defineScenarios(platform);

/** ホームか、そのすぐ下のフォルダー (「ダウンロード」など) にある、`name` のファイル */
async function findInHome(name) {
	const home = os.homedir();
	const entries = await fs.readdir(home, { withFileTypes: true });
	const folders = entries.filter((entry) => entry.isDirectory()).map((entry) => entry.name);
	for (const folder of ['.', ...folders]) {
		const file = path.join(home, folder, name);
		if (await fileExists(file)) return file;
	}
	return null;
}

const waitWindows = (count) =>
	waitFor(appWindows, (windows) => windows.length === count, {
		label: `ウィンドウが${count}つになる`
	});

async function launchWindow(ctx, options) {
	const running = await ctx.launch({ openWindowOnLaunch: true, ...options });
	await waitElement(USER_MENU);
	// キーを打つ前に、前面に出るまで待つ
	await waitFor(activeWindow, (w) => w?.app === 'weblav', { label: 'ウィンドウが前面に出る' });
	return running;
}

/** 共有を1つ作り、ウィンドウで開く */
async function openShare(ctx, running, files) {
	await running.api.createAdmin();
	const folder = await ctx.work('window');
	for (const [name, text] of Object.entries(files))
		await fs.writeFile(path.join(folder, name), text);
	await running.api.addRoot(folder);
	await pressKeys(KEY.ctrl, KEY.r);
	await press({ role: 'link', name: path.basename(folder) });
	await waitElement({ role: 'heading', name: path.basename(folder) });
	return folder;
}

scenario(
	'パスワードを聞かずにこのコンピューターのユーザーで入り、閉じても動き続け、トレイから開き直せる',
	async (ctx) => {
		const running = await launchWindow(ctx);
		await pressKeys(KEY.ctrl, KEY.w);
		await waitWindows(0);
		assert.ok((await weblavPids()).includes(running.pid), '閉じても動いている');
		await pressMenuItem(running.pid, tray.appOpen);
		await waitElement(USER_MENU);
		await pressMenuItem(running.pid, tray.manual);
		await waitWindows(2);
		assert.deepEqual(await openedUrls(), [], 'マニュアルもブラウザーでは開かない');
	}
);

scenario('閉じるときに終了する設定なら、最後のウィンドウを閉じると聞かずに終わる', async (ctx) => {
	const running = await launchWindow(ctx, { onClose: 'quit' });
	await pressMenuItem(running.pid, tray.manual);
	await waitWindows(2);
	await waitFor(activeWindow, (w) => w?.app === 'weblav', { label: 'ウィンドウが前面に出る' });
	await pressKeys(KEY.ctrl, KEY.w);
	await waitWindows(1);
	await sleep(1000);
	assert.ok((await weblavPids()).includes(running.pid), 'ほかのウィンドウが残れば終わらない');
	await waitFor(activeWindow, (w) => w?.app === 'weblav', { label: '残りが前面に出る' });
	await pressKeys(KEY.ctrl, KEY.w);
	await waitFor(weblavPids, (pids) => !pids.includes(running.pid), { label: '終了' });
});

scenario('閉じると終了するかを聞き、選んだ動きを次からは聞かずに使う', async (ctx) => {
	const running = await launchWindow(ctx, { onClose: 'ask' });
	const keep = { role: 'button', name: 'Keep running' };
	await pressKeys(KEY.ctrl, KEY.w);
	await waitElement(keep);
	await press({ role: 'button', name: 'Cancel' });
	await waitFor(
		() => hasElement(keep),
		(shown) => !shown,
		{ label: 'キャンセルでダイアログが閉じる' }
	);
	assert.equal((await appWindows()).length, 1, 'キャンセルではウィンドウを閉じない');

	await pressKeys(KEY.ctrl, KEY.w);
	await focus({ role: 'check box', name: "Don't ask again" });
	await pressKeys(KEY.space);
	await press(keep);
	await waitWindows(0);
	assert.ok((await weblavPids()).includes(running.pid), '実行を続ける');
	await waitFor(
		() => fs.readFile(path.join(HOME, 'config.toml'), 'utf8'),
		(text) => text.includes('on_close = "keep"'),
		{ label: 'config.toml に選んだ動きが書かれる' }
	);

	await pressMenuItem(running.pid, tray.appOpen);
	await waitElement(USER_MENU);
	await waitFor(activeWindow, (w) => w?.app === 'weblav', { label: 'ウィンドウが前面に出る' });
	await pressKeys(KEY.ctrl, KEY.w);
	await waitWindows(0);
});

scenario('ファイルだけを開いたウィンドウを閉じるときは OS の窓で聞き、取り消せる', async (ctx) => {
	if (!(await onGnome())) {
		ctx.t.skip('GNOME でだけ確かめる');
		return;
	}
	const running = await launchWindow(ctx, { onClose: 'ask' });
	await openShare(ctx, running, { 'note.txt': 'hello from weblav e2e' });
	await press({ role: 'link', name: 'note.txt' });
	await waitElement({ role: 'link', name: 'Download' });
	const viewer = await activeWindow();
	await press({ role: 'link', name: 'Open in new tab' });
	await waitWindows(2);
	await waitFor(activeWindow, (w) => w?.app === 'weblav' && w.title !== viewer.title, {
		label: 'ファイルのウィンドウが前面に出る'
	});
	await switchWindow(viewer.title);
	await pressKeys(KEY.ctrl, KEY.w);
	await waitWindows(1);
	assert.equal(await hasElement(USER_MENU), false, 'ファイルのウィンドウが残る');
	await waitFor(activeWindow, (w) => w?.app === 'weblav', { label: '残りが前面に出る' });

	const keep = { role: 'button', name: '実行を続ける' };
	await pressKeys(KEY.ctrl, KEY.w);
	await press({ role: 'button', name: 'キャンセル' });
	await waitFor(
		() => hasElement(keep),
		(shown) => !shown,
		{ label: 'キャンセルで窓が閉じる' }
	);
	assert.equal((await appWindows()).length, 1, 'キャンセルではウィンドウを閉じない');
	await waitFor(activeWindow, (w) => w?.app === 'weblav', { label: 'ウィンドウが前面に戻る' });
	await pressKeys(KEY.ctrl, KEY.w);
	await press(keep);
	await waitWindows(0);
	assert.ok((await weblavPids()).includes(running.pid), '実行を続ける');
});

scenario('保存していない変更があると、閉じる前に確かめ、取り消せる', async (ctx) => {
	await launchWindow(ctx);
	await press(USER_MENU);
	await press({ role: 'menu item', name: 'Admin' });
	await press({ role: 'link', name: 'Site settings' });
	await focus(SITE_NAME);
	await typeText('e2e-unsaved');
	await pressKeys(KEY.ctrl, KEY.w);
	await press({ role: 'button', name: 'キャンセル' });
	await sleep(500);
	assert.equal((await appWindows()).length, 1);
	assert.ok(await hasElement(SITE_NAME), '入力の画面に残る');
	await pressKeys(KEY.ctrl, KEY.w);
	await press({ role: 'button', name: '閉じる' });
	await waitWindows(0);
});

scenario('Ctrl+F で検索バーが出て、Esc で閉じる', async (ctx) => {
	await launchWindow(ctx);
	const before = await elements();
	await pressKeys(KEY.ctrl, KEY.f);
	await waitFor(elements, (now) => now.length > before.length, { label: '検索バーが出る' });
	await pressKeys(KEY.esc);
	await waitFor(elements, (now) => now.length === before.length, { label: '検索バーが閉じる' });
});

scenario('ビューアーの「ダウンロード」は、保存の窓で選んだ所に保存する', async (ctx) => {
	const running = await launchWindow(ctx);
	await openShare(ctx, running, { 'note.txt': 'hello from weblav e2e' });
	const name = `weblav-e2e-${Date.now()}.txt`;
	await press({ role: 'link', name: 'note.txt' });
	await focus({ role: 'link', name: 'Download' });
	const before = await activeWindow();
	await pressKeys(KEY.enter);
	await waitDialog(before);
	// 前面に出た直後は、中身ができる前でキーが落ちることがある
	await sleep(1000);
	// 名前の欄に打つ。初めに開くフォルダーはデスクトップで違うので、保存した所は名前で探す
	await pressKeys(KEY.ctrl, KEY.a);
	await typeText(name);
	await pressKeys(KEY.enter);
	const saved = await waitFor(() => findInHome(name), Boolean, { label: '選んだ名前で保存される' });
	ctx.defer(() => fs.rm(saved, { force: true }));
	assert.equal(await fs.readFile(saved, 'utf8'), 'hello from weblav e2e');
});

scenario(
	'ウィンドウの中の外へのリンクは、既定のブラウザーで開き、ウィンドウは移らない',
	async (ctx) => {
		const running = await launchWindow(ctx);
		// 開いた先は読まないので、待ち受けのない番号でよい (9 などの番号は、WebKitGTK が開くのを断る)
		const url = 'http://127.0.0.1:18399/weblav-e2e';
		const link = { role: 'link', name: 'e2e-outside' };
		await running.api.createAdmin();
		await running.api.json('POST', '/contents', {
			json: { type: 'link', title: link.name, url }
		});
		await pressKeys(KEY.ctrl, KEY.r);
		await press(link);
		await waitFor(openedUrls, (urls) => urls.includes(url), { label: 'ブラウザーに URL が渡る' });
		assert.ok(await hasElement(link));
	}
);
