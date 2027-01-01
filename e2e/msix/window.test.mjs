import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {
	answerMessage,
	appWindows,
	closeWindow,
	fileExists,
	maximizeWindow,
	messageBox,
	openApp,
	packagePids,
	placeWindow,
	platform,
	quit,
	setWorkAreaTop,
	sleep,
	uiLanguageId,
	visibleWindows,
	waitFor,
	waitPackageExit,
	waitRestarted,
	waitSecondExit,
	windowFrame,
	workDir
} from '../lib/windows.mjs';
import { addHtmlPages, serveOutsidePage } from '../lib/common.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { labelsForLangId } from '../lib/tray-labels.mjs';
import { chooseTrayMenuItem, clearTrayGhosts, pressControlKey } from '../lib/windows-tray.mjs';
import { fill, pixelRatio, press, reload, waitElement } from '../lib/windows-web.mjs';

// アプリのウィンドウ (src/tray/app_window/)。中のページは CDP で読む (lib/windows-web.mjs)。画面の文言は、VM の表示言語の日本語

const USERNAME = os.userInfo().username;
const { scenario } = defineScenarios(platform);

const waitWindows = (running, count) =>
	waitFor(
		() => appWindows(running.pid),
		(windows) => windows.length === count,
		{ label: `ウィンドウが${count}つになる`, timeout: 20_000 }
	);

async function launchWindow(ctx) {
	await clearTrayGhosts();
	const running = await ctx.launch({ openWindowOnLaunch: true });
	await waitElement('button', USERNAME);
	return running;
}

async function chooseInTray(running, label) {
	const labels = labelsForLangId(await uiLanguageId());
	await chooseTrayMenuItem(running.pid, labels[label]);
}

/** 共有を1つ作り、ウィンドウで開く */
async function openShare(ctx, running, files) {
	await running.api.createAdmin();
	const folder = await workDir(ctx, 'window');
	for (const [name, text] of Object.entries(files))
		await fs.writeFile(path.join(folder, name), text);
	await running.api.addRoot(folder);
	await reload();
	await press('a', path.basename(folder));
	await waitElement('h1', path.basename(folder));
	return folder;
}

scenario('初めて開くと (設定ファイルが無い起動)、ウィンドウが開く', async (ctx) => {
	const running = await ctx.launch({ firstRun: true });
	await waitWindows(running, 1);
});

scenario(
	'パスワードを聞かずに WebLAV を実行しているユーザーで入り、閉じても動き続け、トレイから開き直せる',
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

scenario('ユーザーメニューの「WebLAV を終了」で終わる', async (ctx) => {
	const running = await launchWindow(ctx);
	await press('button', USERNAME);
	await press('[role=menuitem]', 'WebLAV を終了');
	await waitPackageExit(running.pkg);
});

scenario(
	'ユーザーメニューの「WebLAV を再起動」で起動し直し、開いていたウィンドウを開き直す',
	async (ctx) => {
		await clearTrayGhosts();
		// 設定のとおりなら開かない形にして、開いていたことが引き継がれるのを見る
		const running = await ctx.launch();
		await chooseInTray(running, 'appOpen');
		await waitElement('button', USERNAME);
		await press('button', USERNAME);
		await press('[role=menuitem]', 'WebLAV を再起動');
		const next = await waitRestarted(running);
		ctx.defer(() => quit(next));
		await waitWindows(next, 1);
		await waitElement('button', USERNAME);
	}
);

scenario('閉じて開き直しても再起動しても、ウィンドウの大きさ・位置・拡大率が戻る', async (ctx) => {
	await clearTrayGhosts();
	const running = await ctx.launch();
	// キーが届くよう、トレイから開いて前面に出す
	await chooseInTray(running, 'appOpen');
	const waitRatio = (ok, label) =>
		waitFor(
			() => pixelRatio('button', USERNAME),
			(ratio) => ratio !== null && ok(ratio),
			{ label }
		);
	const original = await waitRatio(() => true, '拡大率を読める');
	const near = (expected) => (ratio) => Math.abs(ratio - expected) < 0.001;
	// 位置を作業領域からの座標と取り違えると、開き直すたびに上へずれる
	const top = await setWorkAreaTop(48);
	ctx.defer(() => setWorkAreaTop(top));
	const place = { x: 60, y: 56, width: 780, height: 600 };
	const window = async (pid) => (await waitWindows({ pid }, 1))[0].hwnd;
	const waitFrame = async (pid, expected, label) => {
		const hwnd = await window(pid);
		await waitFor(
			() => windowFrame(hwnd),
			(frame) => JSON.stringify(frame) === JSON.stringify(expected),
			{ label }
		);
	};
	const reopen = async () => {
		await closeWindow(await window(running.pid));
		await waitWindows(running, 0);
		await chooseInTray(running, 'appOpen');
		await waitElement('button', USERNAME);
	};

	await placeWindow(await window(running.pid), place);
	// VK_ADD (テンキーの +)
	await pressControlKey(0x6b);
	const zoomed = await waitRatio((ratio) => ratio > original + 0.01, 'Ctrl と + で拡大する');
	await reload();
	await sleep(1000);
	await waitRatio(near(zoomed), '読み直しても拡大率が変わらない');

	await reopen();
	const normal = { ...place, maximized: false };
	await waitFrame(running.pid, normal, '閉じて開き直すと、大きさと位置が戻る');
	await waitRatio(near(zoomed), '閉じて開き直すと、拡大率が戻る');

	await maximizeWindow(await window(running.pid), true);
	await waitFor(
		async () => windowFrame(await window(running.pid)),
		// 枠の分だけ作業領域からはみ出すので、上端が 0 を越えるのは、変えた作業領域が効いているときだけ
		(frame) => frame.maximized && frame.y > 0,
		{ label: '最大化すると、変えた作業領域に収まる' }
	);
	await chooseInTray(running, 'restart');
	const next = await waitRestarted(running);
	ctx.defer(() => quit(next));
	await waitElement('button', USERNAME);
	await waitFor(
		async () => windowFrame(await window(next.pid)),
		(frame) => frame.maximized,
		{ label: '再起動すると、最大化して開く' }
	);
	await waitRatio(near(zoomed), '再起動すると、拡大率が戻る');
	await maximizeWindow(await window(next.pid), false);
	await waitFrame(next.pid, normal, '最大化をやめると、その前の大きさと位置に戻る');

	// 再起動の直後はほかの窓が前面のことがあるので、トレイから前に出してからキーを送る
	await chooseInTray(next, 'appOpen');
	await waitFor(
		async () => {
			// VK_0。前面に出る前に送ったキーは届かないので、効くまで送り直す
			await pressControlKey(0x30);
			return pixelRatio('button', USERNAME);
		},
		(ratio) => ratio !== null && near(original)(ratio),
		{ label: 'Ctrl+0 は、戻した拡大率でなく 100% にする', interval: 500 }
	);
});

scenario('動いている間にもう一度起動すると、動いているほうのウィンドウが出る', async (ctx) => {
	const running = await ctx.launch();
	assert.deepEqual(await appWindows(running.pid), []);
	await openApp(running.pkg);
	await waitWindows(running, 1);
	await openApp(running.pkg);
	await waitSecondExit(running);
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
		await answerMessage(box.hwnd, ok);
		await waitFor(
			() => messageBox(running.pid),
			(shown) => !shown,
			{ label: '窓が閉じる' }
		);
		await waitWindows(running, ok ? 0 : 1);
	}
});

scenario(
	'ビューアーの「ダウンロード」で、ダウンロードのフォルダーに保存し、出た一覧は少したつと閉じる',
	async (ctx) => {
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
		const isList = (w) => w.className === 'Chrome_WidgetWin_1' && w.title === '';
		await waitFor(visibleWindows, (windows) => windows.some(isList), {
			label: 'ダウンロードの一覧が出る'
		});
		await waitFor(visibleWindows, (windows) => !windows.some(isList), {
			label: 'ダウンロードの一覧が閉じる',
			timeout: 20_000
		});
		assert.equal((await appWindows(running.pid)).length, 1);
	}
);

scenario(
	'ウィンドウの中の外へのリンクは、既定のブラウザーで開き、ウィンドウは移らない',
	async (ctx) => {
		const running = await launchWindow(ctx);
		await running.api.createAdmin();
		const { port, requests } = await serveOutsidePage(ctx);
		await running.api.json('POST', '/contents', {
			json: {
				type: 'link',
				title: 'e2e-outside',
				url: `http://127.0.0.1:${port}/outside`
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

scenario(
	'HTML ページは、アプリの2つ目のウィンドウで開き、スクリプトが動き、中のリンクで移れる',
	async (ctx) => {
		const running = await launchWindow(ctx);
		const folder = await openShare(ctx, running, {});
		await addHtmlPages(running.api, folder, 'e2e-pages');
		await press('a', 'WebLAV');
		await press('a', 'e2e-pages');
		await waitWindows(running, 2);
		await waitElement('h1', 'e2e スクリプトが動いた');
		await press('a', 'e2e 次へ');
		await waitElement('h1', 'e2e 次のページ');
		await waitElement('h1', 'ホーム');
		assert.equal((await appWindows(running.pid)).length, 2, '同じウィンドウの中で移る');
	}
);
