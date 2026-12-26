// トレイのアイコンのメニュー (src/tray/)。文言は、ロケールの環境変数 (LANG) で出る (src/tray/mod.rs の tray_locale)
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {
	HOME,
	KEY,
	PORT,
	activeWindow,
	appWindows,
	occupyPort,
	pressKeys,
	pressMenuItem,
	pressSubmenuItem,
	quit,
	readMenu,
	readSubmenu,
	sleep,
	waitFor,
	waitRestarted,
	weblavPids,
	platform
} from '../lib/linux.mjs';
import { waitApi } from '../lib/common.mjs';
import { waitElement } from '../lib/linux-web.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { LANGUAGE_NAMES, TRAY_LABELS } from '../lib/tray-labels.mjs';

const titles = (items) => items.map((item) => item.title);

const { scenario } = defineScenarios(platform);

async function checkLocale(ctx, locale, labels) {
	const running = await ctx.launch({ locale });
	assert.deepEqual(titles(await readMenu(running.pid)), [
		labels.appOpen,
		labels.manual,
		'',
		labels.language,
		labels.loginItem,
		'',
		labels.restart,
		labels.quit
	]);
}

scenario('LANG=ja_JP.UTF-8 では、メニューが日本語で出る', (ctx) =>
	checkLocale(ctx, 'ja_JP.UTF-8', TRAY_LABELS.ja)
);
scenario('LANG=en_US.UTF-8 では、メニューが英語で出る', (ctx) =>
	checkLocale(ctx, 'en_US.UTF-8', TRAY_LABELS.en)
);

scenario(
	'設定のポートが使われていると次の番号で動き、メニューの先頭に押せない項目でそう出て、ポートを変えると消える',
	async (ctx) => {
		const configured = PORT + 10;
		const blocker = await occupyPort(configured);
		ctx.defer(() => blocker.kill());
		const running = await ctx.launch({ port: configured });
		assert.equal(running.port, configured + 1);
		const items = await readMenu(running.pid);
		assert.equal(items[0].title, TRAY_LABELS.ja.portMoved(configured, configured + 1));
		assert.equal(items[0].enabled, false, 'ポートの知らせは押せない');
		assert.equal(items[1].title, '', '知らせの下に区切りがある');
		// 動いている間にポートを変えると、新しいポートでも応答し、知らせは消える
		await running.api.createAdmin();
		await running.api.changePort(configured + 2);
		await waitApi(configured + 2);
		assert.equal(await running.api.status('GET', '/password-policy'), 200, '前のポートでも開ける');
		await waitFor(
			() => readMenu(running.pid),
			(menu) => menu[0].title === TRAY_LABELS.ja.appOpen,
			{ label: 'ポートの知らせと区切りが消える' }
		);
	}
);

scenario('「表示言語」で選んだ言語にメニューが変わり、config.toml に残る', async (ctx) => {
	const labels = TRAY_LABELS.ja;
	const running = await ctx.launch();
	assert.deepEqual(
		(await readSubmenu(running.pid, labels.language)).map(({ title, checked }) => ({
			title,
			checked
		})),
		[
			{ title: labels.systemLanguage, checked: true },
			{ title: LANGUAGE_NAMES.ja, checked: false },
			{ title: LANGUAGE_NAMES.en, checked: false }
		]
	);
	await pressSubmenuItem(running.pid, labels.language, LANGUAGE_NAMES.en);
	const chosen = TRAY_LABELS.en;
	await waitFor(
		() => readMenu(running.pid),
		(items) => titles(items).includes(chosen.quit),
		{ label: '選んだ言語でメニューが出る' }
	);
	const sub = await readSubmenu(running.pid, chosen.language);
	assert.deepEqual(
		sub.filter((item) => item.checked).map((item) => item.title),
		[LANGUAGE_NAMES.en]
	);
	await waitFor(
		() => fs.readFile(path.join(HOME, 'config.toml'), 'utf8'),
		(text) => text.includes('language = "en"') && text.includes('open_window_on_launch = false'),
		{ label: 'config.toml に選んだ言語が書かれる' }
	);
});

scenario('config.toml で決めた言語で、LANG によらずメニューが出る', async (ctx) => {
	const running = await ctx.launch({
		locale: 'ja_JP.UTF-8',
		trayLanguage: 'en'
	});
	const items = await readMenu(running.pid);
	assert.ok(titles(items).includes(TRAY_LABELS.en.quit), JSON.stringify(titles(items)));
});

scenario(
	'トレイの「再起動」で起動し直し、同じデータで応答し、閉じていたウィンドウは開かない',
	async (ctx) => {
		// 設定のとおりなら開く形にして、閉じていたことが引き継がれるのを見る
		const running = await ctx.launch({ openWindowOnLaunch: true });
		await running.api.createAdmin();
		await waitElement({ role: 'combo box', name: os.userInfo().username });
		await waitFor(activeWindow, (w) => w?.app === 'weblav', { label: 'ウィンドウが前面に出る' });
		await pressKeys(KEY.ctrl, KEY.w);
		await waitFor(appWindows, (windows) => windows.length === 0, { label: 'ウィンドウが閉じる' });
		await pressMenuItem(running.pid, TRAY_LABELS.ja.restart);
		const next = await waitRestarted(running);
		ctx.defer(() => quit(next));
		await next.api.login();
		assert.deepEqual(await weblavPids(), [next.pid], '前のプロセスは残らない');
		await sleep(1000);
		assert.deepEqual(await appWindows(), [], '閉じていたウィンドウは開かない');
	}
);

scenario('「終了」でプロセスが終わる', async (ctx) => {
	const running = await ctx.launch();
	const { pid } = running;
	await pressMenuItem(pid, TRAY_LABELS.ja.quit);
	await waitFor(
		() => weblavPids(),
		(pids) => !pids.includes(pid),
		{ label: '終了' }
	);
});
