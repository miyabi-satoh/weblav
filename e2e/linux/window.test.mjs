// アプリのウィンドウ (src/tray/app_window/)。中のページはアクセシビリティで読み、キーは本物の入力で押す
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {
	KEY,
	activeWindow,
	appWindows,
	openedUrls,
	platform,
	pressKeys,
	pressMenuItem,
	sleep,
	typeText,
	waitFor,
	weblavPids
} from '../lib/linux.mjs';
import { elements, focus, hasElement, press, waitElement } from '../lib/linux-web.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { TRAY_LABELS } from '../lib/tray-labels.mjs';

const tray = TRAY_LABELS.ja;
const USER_MENU = { role: 'button', name: os.userInfo().username };
// ページは英語で出る (WebKitGTK は setlocale で決まる言語を使い、VM に日本語のロケールが無い)。窓とメニューは `LANG` で日本語になる
const SITE_NAME = { role: 'entry', name: 'Site name' };

const { scenario } = defineScenarios(platform);

const waitWindows = (count) =>
	waitFor(appWindows, (windows) => windows.length === count, {
		label: `ウィンドウが${count}つになる`
	});

async function launchWindow(ctx) {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	await waitElement(USER_MENU).catch(async (e) => {
		const { execFileSync } = await import('node:child_process');
		console.log(
			execFileSync(
				'python3',
				[path.join(import.meta.dirname, '../lib/atspi.py'), 'tree', 'weblav'],
				{ encoding: 'utf8' }
			)
		);
		console.log(
			execFileSync(
				'gdbus',
				[
					'call',
					'--session',
					'--dest',
					'org.a11y.Bus',
					'--object-path',
					'/org/a11y/bus',
					'--method',
					'org.freedesktop.DBus.Properties.GetAll',
					'org.a11y.Status'
				],
				{ encoding: 'utf8' }
			)
		);
		throw e;
	});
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
	const saved = path.join(await ctx.work('save'), 'saved.txt');
	await press({ role: 'link', name: 'note.txt' });
	await press({ role: 'link', name: 'Download' });
	await waitFor(appWindows, (windows) => windows.length === 2, { label: '保存の窓が出る' });
	await sleep(500);
	await pressKeys(KEY.ctrl, KEY.a);
	await typeText(saved);
	await pressKeys(KEY.enter);
	await waitFor(
		() => fs.readFile(saved, 'utf8').catch(() => null),
		(text) => text !== null,
		{
			label: '保存される'
		}
	);
	assert.equal(await fs.readFile(saved, 'utf8'), 'hello from weblav e2e');
});

scenario(
	'ウィンドウの中の外へのリンクは、既定のブラウザーで開き、ウィンドウは移らない',
	async (ctx) => {
		const running = await launchWindow(ctx);
		const url = 'http://127.0.0.1:9/weblav-e2e';
		await openShare(ctx, running, { 'page.md': `[e2e-link](${url})\n` });
		await press({ role: 'link', name: 'page.md' });
		await press({ role: 'link', name: 'e2e-link' });
		await waitFor(openedUrls, (urls) => urls.includes(url), { label: 'ブラウザーに URL が渡る' });
		assert.ok(await hasElement({ role: 'link', name: 'e2e-link' }));
	}
);
