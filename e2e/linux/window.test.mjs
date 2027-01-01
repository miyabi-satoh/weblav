// アプリのウィンドウ (src/tray/app_window/)。中のページはアクセシビリティで読み、キーは本物の入力で押す
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {
	KEY,
	activeWindow,
	appWindows,
	desktopName,
	fileExists,
	openedUrls,
	platform,
	pressKeys,
	pressMenuItem,
	quit,
	sleep,
	typeText,
	waitDialog,
	waitFor,
	waitRestarted,
	weblavPids
} from '../lib/linux.mjs';
import {
	USER_MENU,
	elementSize,
	elements,
	focus,
	hasElement,
	launchWindow,
	openSiteSettings,
	press,
	waitElement,
	waitWindowReady,
	waitWindows,
	windowSize
} from '../lib/linux-web.mjs';
import { addHtmlPages } from '../lib/common.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { TRAY_LABELS } from '../lib/tray-labels.mjs';

const tray = TRAY_LABELS.ja;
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
	'パスワードを聞かずに WebLAV を実行しているユーザーで入り、閉じても動き続け、トレイから開き直せる',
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

scenario(
	'ユーザーメニューの「WebLAV を再起動」で起動し直し、開いていたウィンドウを開き直す',
	async (ctx) => {
		// 設定のとおりなら開かない形にして、開いていたことが引き継がれるのを見る
		const running = await ctx.launch();
		await pressMenuItem(running.pid, tray.appOpen);
		await waitWindowReady();
		await press(USER_MENU);
		await press({ role: 'menu item', name: 'Restart WebLAV' });
		const next = await waitRestarted(running);
		ctx.defer(() => quit(next));
		await waitWindows(1);
		await waitElement(USER_MENU);
	}
);

scenario('閉じて開き直しても再起動しても、ウィンドウの大きさと拡大率が戻る', async (ctx) => {
	const running = await launchWindow(ctx);
	const readWindow = () => waitFor(windowSize, Boolean, { label: 'ウィンドウの大きさを読める' });
	// Hyprland はウィンドウを並べて大きさを決めるので、大きさは GNOME で見る。位置は、Wayland のアプリからは決められない
	if (desktopName() === 'gnome') {
		const before = await readWindow();
		// GNOME の、キーで大きさを変える操作。最初の矢印で動かす辺を選び、反対の矢印で縮める
		await pressKeys(KEY.alt, KEY.f8);
		for (const [edge, back] of [
			[KEY.right, KEY.left],
			[KEY.down, KEY.up]
		]) {
			await pressKeys(edge);
			for (let i = 0; i < 3; i++) await pressKeys(back);
		}
		await pressKeys(KEY.enter);
		await waitFor(
			windowSize,
			(size) => size?.width < before.width && size?.height < before.height,
			{ label: 'ウィンドウが小さくなる' }
		);
	}
	// 拡大率は、いつも見えているボタンの高さで見る
	const buttonSize = () => elementSize(USER_MENU);
	const original = await waitFor(buttonSize, Boolean, { label: 'ボタンの大きさを読める' });
	await pressKeys(KEY.ctrl, KEY.keypadPlus);
	const zoomed = await waitFor(buttonSize, (size) => size?.height > original.height, {
		label: 'ボタンが大きくなる'
	});
	const window = await readWindow();

	const waitRestored = async (when) => {
		await waitWindowReady();
		await waitFor(windowSize, (size) => JSON.stringify(size) === JSON.stringify(window), {
			label: `${when}、大きさ ${JSON.stringify(window)} が戻る`
		});
		await waitFor(buttonSize, (size) => size?.height === zoomed.height, {
			label: `${when}、拡大率が戻る`
		});
	};
	await pressKeys(KEY.ctrl, KEY.w);
	await waitWindows(0);
	await pressMenuItem(running.pid, tray.appOpen);
	await waitRestored('閉じて開き直すと');

	await press(USER_MENU);
	await press({ role: 'menu item', name: 'Restart WebLAV' });
	const next = await waitRestarted(running);
	ctx.defer(() => quit(next));
	await waitRestored('再起動すると');
	await pressKeys(KEY.ctrl, KEY.zero);
	await waitFor(buttonSize, (size) => size?.height === original.height, {
		label: 'Ctrl+0 は、戻した拡大率でなく 100% にする'
	});
});

scenario('保存していない変更があると、閉じる前に確かめ、取り消せる', async (ctx) => {
	await launchWindow(ctx);
	await openSiteSettings();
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

scenario('保存の窓は「ダウンロード」フォルダーで開き、付けた名前で保存する', async (ctx) => {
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
	// 名前の欄に打つ。違うフォルダーで開いたときも消せるよう、保存した所は名前で探す
	await pressKeys(KEY.ctrl, KEY.a);
	await typeText(name);
	await pressKeys(KEY.enter);
	const saved = await waitFor(() => findInHome(name), Boolean, { label: '選んだ名前で保存される' });
	ctx.defer(() => fs.rm(saved, { force: true }));
	// 「ダウンロード」フォルダーを決めていないデスクトップ (xdg-user-dirs のない Hyprland など) では、ホームで開く
	const { stdout } = spawnSync('xdg-user-dir', ['DOWNLOAD'], { encoding: 'utf8' });
	assert.equal(path.dirname(saved), stdout?.trim() || os.homedir());
	await waitFor(
		() => fs.readFile(saved, 'utf8'),
		(text) => text === 'hello from weblav e2e',
		{ label: '中身も保存される' }
	);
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

scenario(
	'HTML ページは、アプリの2つ目のウィンドウで開き、スクリプトが動き、中のリンクで移れる',
	async (ctx) => {
		const running = await launchWindow(ctx);
		const folder = await openShare(ctx, running, {});
		await addHtmlPages(running.api, folder, 'e2e-pages');
		await press({ role: 'link', name: 'WebLAV' });
		await press({ role: 'link', name: 'e2e-pages' });
		await waitWindows(2);
		await waitElement({ role: 'heading', name: 'e2e スクリプトが動いた' });
		// Enter は前面のウィンドウに届くので、2つ目が前面に出るのを待つ
		await waitFor(activeWindow, (w) => w?.title === 'weblav e2e', {
			label: '2つ目のウィンドウが前面に出る'
		});
		await press({ role: 'link', name: 'e2e 次へ' });
		await waitElement({ role: 'heading', name: 'e2e 次のページ' });
		assert.equal((await appWindows()).length, 2, '同じウィンドウの中で移る');
		assert.deepEqual(await openedUrls(), [], 'ブラウザーでは開かない');
	}
);

scenario(
	'ページを動かすプロセスが落ちると自動で読み直し、続けて落ちた後も Ctrl+R で戻る',
	async (ctx) => {
		await launchWindow(ctx);
		// VM の中なので、WebKit を使うほかのアプリのものまで止めてよい
		const pids = () =>
			spawnSync('pgrep', ['-f', 'WebKitWebProcess'], { encoding: 'utf8' })
				.stdout.split('\n')
				.filter(Boolean);
		const crash = () => {
			const before = pids();
			assert.ok(before.length > 0, 'ページを動かすプロセスがある');
			spawnSync('kill', ['-9', ...before]);
			return () => pids().some((pid) => !before.includes(pid));
		};
		for (const count of [1, 2]) {
			const restarted = crash();
			await waitFor(restarted, Boolean, { label: `${count} 回目は自動で読み直す` });
			await waitWindowReady();
		}
		const restarted = crash();
		// 遅れて読み直さないことを一定時間見る
		await sleep(3000);
		assert.ok(!restarted(), '続けて落ちるときは、読み直し続けない');
		await pressKeys(KEY.ctrl, KEY.r);
		await waitFor(restarted, Boolean, { label: '再読み込みで動き出す' });
		await waitWindowReady();
	}
);
