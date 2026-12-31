// メニューバーの項目と言語を確認する。
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
	platform,
	PORT,
	occupyConfiguredPort,
	HOME,
	pressSubmenuItem,
	readMenu,
	readSubmenu,
	waitFor
} from '../lib/macos.mjs';
import { changePortWhileRunning, restoreBackup } from '../lib/common.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import {
	initialLanguageItems,
	LANGUAGE_NAMES,
	menuTitles,
	TRAY_LABELS
} from '../lib/tray-labels.mjs';
import { otherLanguage, trayLabels } from './fixtures.mjs';

// メニューバーのアイコンのメニュー (src/tray/)。文言は OS の優先する言語で出る

const titles = (items) => items.map((item) => item.title);

const { scenario } = defineScenarios(platform);

scenario('メニューは OS の表示言語で出る', async (ctx) => {
	const labels = await trayLabels();
	const running = await ctx.launch();
	const items = await readMenu(running.pid);
	const shown = titles(items).map((title) =>
		title === labels.loginItemNeedsApproval ? labels.loginItem : title
	);
	assert.deepEqual(shown, menuTitles(labels));
});

scenario(
	'設定のポートが使われていると次の番号で動き、メニューの先頭に押せない項目でそう出る。ポートを変えると消え、復元で使えないポートに戻すとまた出る',
	async (ctx) => {
		const labels = await trayLabels();
		const configured = PORT + 10;
		await occupyConfiguredPort(ctx, configured);
		const running = await ctx.launch({ port: configured });
		assert.equal(running.port, configured + 1);
		const items = await readMenu(running.pid);
		assert.equal(items[0].title, labels.portMoved(configured, configured + 1));
		assert.equal(items[0].enabled, false, 'ポートの知らせは押せない');
		assert.equal(items[1].title, '', '知らせの下に区切りがある');
		const other = otherLanguage(labels);
		await pressSubmenuItem(running.pid, labels.language, LANGUAGE_NAMES[other]);
		await waitFor(
			() => readMenu(running.pid),
			(menu) => menu[0].title === TRAY_LABELS[other].portMoved(configured, configured + 1),
			{ label: 'ポートの知らせも選んだ言語で出る' }
		);
		// 動いている間にポートを変えると、新しいポートでも応答し、知らせは消える
		const backup = await changePortWhileRunning(running.api, configured + 2);
		await waitFor(
			() => readMenu(running.pid),
			(menu) => menu[0].title === TRAY_LABELS[other].appOpen,
			{ label: 'ポートの知らせと区切りが消える' }
		);
		// バックアップのポートはまだ使われているので、今のポートで動き続けて、また知らせる
		await restoreBackup(running.api, backup);
		const restored = await waitFor(
			() => readMenu(running.pid),
			(menu) => menu[0].title === TRAY_LABELS[other].portMoved(configured, configured + 2),
			{ label: '戻したポートを使えない知らせが出る' }
		);
		assert.equal(restored[1].title, '', '知らせの下に区切りがある');
	}
);

scenario('「表示言語」で選んだ言語にメニューが変わり、config.toml に残る', async (ctx) => {
	const labels = await trayLabels();
	const running = await ctx.launch();
	assert.deepEqual(
		(await readSubmenu(running.pid, labels.language)).map(({ title, checked }) => ({
			title,
			checked
		})),
		initialLanguageItems(labels)
	);
	// OS の表示言語と違うほうを選ぶ
	const other = otherLanguage(labels);
	await pressSubmenuItem(running.pid, labels.language, LANGUAGE_NAMES[other]);
	const chosen = TRAY_LABELS[other];
	await waitFor(
		() => readMenu(running.pid),
		(items) => titles(items).includes(chosen.quit),
		{ label: '選んだ言語でメニューが出る' }
	);
	const sub = await readSubmenu(running.pid, chosen.language);
	assert.deepEqual(
		sub.filter((item) => item.checked).map((item) => item.title),
		[LANGUAGE_NAMES[other]]
	);
	await pressSubmenuItem(running.pid, chosen.language, LANGUAGE_NAMES[other]);
	// 押した印はメニューが先に付け外しし、アプリが後から付け直すので、落ち着くまで待つ
	await waitFor(
		async () =>
			(await readSubmenu(running.pid, chosen.language))
				.filter((item) => item.checked)
				.map((item) => item.title),
		(checked) => checked.length === 1 && checked[0] === LANGUAGE_NAMES[other],
		{ label: '選んである言語を押し直しても、その言語だけに印がある' }
	);
	await waitFor(
		() => fs.readFile(path.join(HOME, 'config.toml'), 'utf8'),
		(text) =>
			text.includes(`language = "${other}"`) && text.includes('open_window_on_launch = false'),
		{ label: 'config.toml に選んだ言語が書かれる' }
	);
});

scenario('config.toml で決めた言語で、OS の表示言語によらずメニューが出る', async (ctx) => {
	const labels = await trayLabels();
	const other = otherLanguage(labels);
	const running = await ctx.launch({ trayLanguage: other });
	const items = await readMenu(running.pid);
	assert.ok(titles(items).includes(TRAY_LABELS[other].quit), JSON.stringify(titles(items)));
});
