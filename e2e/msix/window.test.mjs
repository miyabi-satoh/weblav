import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import {
	answerMessage,
	appDirs,
	appWindows,
	closeWindow,
	fileExists,
	messageBox,
	openApp,
	packagePids,
	platform,
	sleep,
	uiLanguageId,
	visibleWindows,
	waitFor,
	workDir
} from '../lib/windows.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { labelsForLangId } from '../lib/tray-labels.mjs';
import { clearTrayGhosts, clickTrayMenuItem, openTrayMenu } from '../lib/windows-tray.mjs';
import { fill, press, reload, waitElement, waitGone } from '../lib/windows-web.mjs';

// アプリのウィンドウ (src/tray/app_window/)。中のページは CDP で読む (lib/windows-web.mjs)。画面の文言は、VM の表示言語の日本語

const USERNAME = os.userInfo().username;
const { scenario } = defineScenarios(platform);

const waitWindows = (running, count) =>
	waitFor(
		() => appWindows(running.pid),
		(windows) => windows.length === count,
		{ label: `ウィンドウが${count}つになる`, timeout: 20_000 }
	);

async function launchWindow(ctx, options) {
	await clearTrayGhosts();
	const running = await ctx.launch({ openWindowOnLaunch: true, ...options });
	await waitElement('button', USERNAME);
	return running;
}

async function chooseInTray(running, label) {
	const labels = labelsForLangId(await uiLanguageId());
	const { hwnd } = await openTrayMenu(running.pid);
	await clickTrayMenuItem(hwnd, labels[label]);
}

/** 共有を1つ作り、ウィンドウで開く */
async function openShare(ctx, running, files) {
	await running.api.createAdmin();
	const folder = await workDir('window');
	ctx.deferAfterStop(() => fs.rm(folder, { recursive: true, force: true }));
	for (const [name, text] of Object.entries(files))
		await fs.writeFile(path.join(folder, name), text);
	await running.api.addRoot(folder);
	await reload();
	await press('a', path.basename(folder));
	await waitElement('h1', path.basename(folder));
}

scenario('初めて開くと (設定ファイルが無い起動)、ウィンドウが開く', async (ctx) => {
	const running = await ctx.launch({ firstRun: true });
	await waitWindows(running, 1);
});

scenario(
	'パスワードを聞かずにこのコンピューターのユーザーで入り、閉じても動き続け、トレイから開き直せる',
	async (ctx) => {
		const running = await launchWindow(ctx);
		const [window] = await appWindows(running.pid);
		await closeWindow(window.hwnd);
		await waitWindows(running, 0);
		assert.deepEqual(await packagePids(running.pkg), [running.pid], '閉じても動いている');
		await chooseInTray(running, 'appOpen');
		await waitElement('button', USERNAME);
		await chooseInTray(running, 'manual');
		await waitWindows(running, 2);
	}
);

scenario('閉じると終了するかを聞き、選んだ動きを次からは聞かずに使う', async (ctx) => {
	const running = await launchWindow(ctx, { onClose: 'ask' });
	const closeOnly = async () => closeWindow((await appWindows(running.pid))[0].hwnd);
	await closeOnly();
	await press('label', '次回から確認しない');
	await press('button', 'キャンセル');
	await waitGone('button', '実行を続ける');
	assert.equal((await appWindows(running.pid)).length, 1, 'キャンセルではウィンドウを閉じない');

	await closeOnly();
	await press('label', '次回から確認しない');
	await press('button', '実行を続ける');
	await waitWindows(running, 0);
	assert.deepEqual(await packagePids(running.pkg), [running.pid], '実行を続ける');
	await waitFor(
		() => fs.readFile(path.join(appDirs(running.pkg).config, 'config.toml'), 'utf8'),
		(text) => text.includes('on_close = "keep"'),
		{ label: 'config.toml に選んだ動きが書かれる' }
	);

	await chooseInTray(running, 'appOpen');
	await waitElement('button', USERNAME);
	await closeOnly();
	await waitWindows(running, 0);
});

scenario('ファイルだけを開いたウィンドウを閉じるときは OS の窓で聞き、取り消せる', async (ctx) => {
	const running = await launchWindow(ctx, { onClose: 'ask' });
	await openShare(ctx, running, { 'note.txt': 'hello from weblav e2e' });
	const [first] = await appWindows(running.pid);
	await press('a', 'note.txt');
	await press('a', '新しいタブで開く');
	await waitWindows(running, 2);
	await closeWindow(first.hwnd);
	await waitWindows(running, 1);
	const [file] = await appWindows(running.pid);
	assert.notEqual(file.hwnd, first.hwnd, 'ファイルのウィンドウが残る');
	for (const button of ['cancel', 'no']) {
		await closeWindow(file.hwnd);
		const box = await waitFor(() => messageBox(running.pid), Boolean, { label: 'OS の窓が出る' });
		await answerMessage(box.hwnd, button);
		await waitFor(
			() => messageBox(running.pid),
			(shown) => !shown,
			{ label: 'OS の窓が閉じる' }
		);
		await waitWindows(running, button === 'cancel' ? 1 : 0);
	}
	assert.deepEqual(await packagePids(running.pkg), [running.pid], '実行を続ける');
});

scenario('ユーザーメニューの「WebLAV を終了」で終わる', async (ctx) => {
	const running = await launchWindow(ctx);
	await press('button', USERNAME);
	await press('[role=menuitem]', 'WebLAV を終了');
	await waitFor(
		() => packagePids(running.pkg),
		(pids) => pids.length === 0,
		{ label: '終了' }
	);
});

scenario('動いている間にもう一度起動すると、動いているほうのウィンドウが出る', async (ctx) => {
	const running = await ctx.launch();
	assert.deepEqual(await appWindows(running.pid), []);
	await openApp(running.pkg);
	await waitWindows(running, 1);
	await openApp(running.pkg);
	await waitFor(
		() => packagePids(running.pkg),
		(pids) => pids.length === 1 && pids[0] === running.pid,
		{ label: '2つ目が終わり、動いているほうは残る' }
	);
	await sleep(1000);
	assert.equal((await appWindows(running.pid)).length, 1, '出ているウィンドウを使う');
});

scenario('保存していない変更があると、閉じる前に確かめ、取り消せる', async (ctx) => {
	const running = await launchWindow(ctx);
	await press('button', USERNAME);
	await press('[role=menuitem]', '管理ページ');
	await press('a', 'サイト設定');
	await fill('サイト名', 'e2e-unsaved');
	const [window] = await appWindows(running.pid);
	for (const ok of [false, true]) {
		await closeWindow(window.hwnd);
		const box = await waitFor(() => messageBox(running.pid), Boolean, {
			label: '確かめの窓が出る'
		});
		await answerMessage(box.hwnd, ok ? 'ok' : 'cancel');
		await waitFor(
			() => messageBox(running.pid),
			(shown) => !shown,
			{ label: '窓が閉じる' }
		);
		await waitWindows(running, ok ? 0 : 1);
	}
});

scenario('ビューアーの「ダウンロード」で、ダウンロードのフォルダーに保存する', async (ctx) => {
	const running = await launchWindow(ctx);
	const name = `weblav-e2e-${Date.now()}.txt`;
	await openShare(ctx, running, { [name]: 'hello from weblav e2e' });
	const saved = path.join(os.homedir(), 'Downloads', name);
	ctx.defer(() => fs.rm(saved, { force: true }));
	await press('a', name);
	await press('a', 'ダウンロード');
	await waitFor(() => fileExists(saved), Boolean, { label: '保存される', timeout: 20_000 });
	assert.equal(await fs.readFile(saved, 'utf8'), 'hello from weblav e2e');
	// 右上の一覧は、WebView2 のプロセスの、題のない別の窓で出る
	await waitFor(
		visibleWindows,
		(windows) => windows.some((w) => w.className === 'Chrome_WidgetWin_1' && w.title === ''),
		{ label: 'ダウンロードの一覧が出る' }
	);
	assert.equal((await appWindows(running.pid)).length, 1);
});

scenario(
	'ウィンドウの中の外へのリンクは、既定のブラウザーで開き、ウィンドウは移らない',
	async (ctx) => {
		const running = await launchWindow(ctx);
		await running.api.createAdmin();
		const requests = [];
		const server = http.createServer((req, res) => {
			requests.push(req.url);
			res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
			res.end('<!doctype html><title>weblav e2e</title><script>window.close()</script>');
		});
		await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
		ctx.defer(async () => {
			server.closeAllConnections();
			await new Promise((resolve) => server.close(resolve));
		});
		await running.api.json('POST', '/contents', {
			json: {
				type: 'link',
				title: 'e2e-outside',
				url: `http://127.0.0.1:${server.address().port}/outside`
			}
		});
		await reload();
		await press('a', 'e2e-outside');
		await waitFor(
			() => requests,
			(urls) => urls.includes('/outside'),
			{ label: '既定のブラウザーが開く', timeout: 30_000 }
		);
		await waitElement('h1', 'ホーム');
		assert.equal((await appWindows(running.pid)).length, 1);
	}
);
