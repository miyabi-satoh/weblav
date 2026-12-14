// トレイのアイコンのメニュー (src/tray/)。文言は、ロケールの環境変数 (LANG) で出る (src/tray/mod.rs の tray_locale)
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
	HOME,
	PORT,
	occupyPort,
	pressMenuItem,
	pressSubmenuItem,
	readMenu,
	readSubmenu,
	waitFor,
	weblavPids,
	platform
} from '../lib/linux.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { LANGUAGE_NAMES, TRAY_LABELS } from '../lib/tray-labels.mjs';

const titles = (items) => items.map((item) => item.title);

const { scenario } = defineScenarios(platform);

async function checkLocale(ctx, locale, labels) {
	const running = await ctx.launch({ locale });
	// 管理者がいるかは起動の後に問い合わせるので、出るまで待つ
	const before = await waitFor(
		() => readMenu(running.pid),
		(items) => items[0]?.title === labels.setup,
		{ label: '「セットアップ」が出る' }
	);
	assert.deepEqual(titles(before), [
		labels.setup,
		labels.open,
		labels.manual,
		'',
		labels.language,
		labels.loginItem,
		'',
		labels.quit
	]);

	await running.api.createAdmin();
	await waitFor(
		() => readMenu(running.pid),
		(items) => !titles(items).includes(labels.setup),
		{ label: '管理者を作ると「セットアップ」が消える' }
	);
}

scenario(
	'LANG=ja_JP.UTF-8 では、管理者がいないうちは先頭に「セットアップ」が出て、作ると消える',
	(ctx) => checkLocale(ctx, 'ja_JP.UTF-8', TRAY_LABELS.ja)
);
scenario(
	'LANG=en_US.UTF-8 では、管理者がいないうちは先頭に「セットアップ」が出て、作ると消える',
	(ctx) => checkLocale(ctx, 'en_US.UTF-8', TRAY_LABELS.en)
);

scenario(
	'設定のポートが使われていると次の番号で動き、メニューの先頭に押せない項目でそう出る',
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
		(text) => text.includes('language = "en"') && text.includes('open_setup_on_launch = false'),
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

scenario('「終了する」でプロセスが終わる', async (ctx) => {
	const running = await ctx.launch();
	const { pid } = running;
	await pressMenuItem(pid, TRAY_LABELS.ja.quit);
	await waitFor(
		() => weblavPids(),
		(pids) => !pids.includes(pid),
		{ label: '終了する' }
	);
});
