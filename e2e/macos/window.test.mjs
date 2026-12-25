// アプリのウィンドウと macOS のメニューを確認する。
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {
	countElements,
	elementFrame,
	hasElement,
	press,
	pressAppMenuItem,
	pressKey,
	typeInto,
	waitElement
} from '../lib/macos-web.mjs';
import {
	platform,
	APP_NAME,
	HOME,
	jxa,
	onScreenWindowCount,
	preferredLanguage,
	pressMenuItem,
	readMenu,
	quit,
	readLog,
	weblavPids,
	waitFor
} from '../lib/macos.mjs';
import { MAIN_MENU_PROCESS } from '../lib/macos-jxa.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { TRAY_LABELS, labelsFor } from '../lib/tray-labels.mjs';
import { withShareWindow } from './fixtures.mjs';

const { scenario } = defineScenarios(platform);

const LABELS = {
	ja: {
		manualTitle: 'マニュアル - WebLAV',
		menus: {
			[APP_NAME]: [
				'WebLAV について',
				'WebLAV を隠す',
				'ほかを隠す',
				'すべてを表示',
				'WebLAV を終了'
			],
			編集: [
				'取り消す',
				'やり直す',
				'カット',
				'コピー',
				'ペースト',
				'すべてを選択',
				'検索...',
				'次を検索',
				'前を検索',
				'選択部分を検索に使用'
			],
			表示: ['戻る', '進む', 'ページを再読み込み', '実際のサイズ', '拡大', '縮小'],
			ウインドウ: ['しまう', '拡大/縮小', 'ウインドウを閉じる'],
			ヘルプ: ['WebLAV マニュアル']
		},
		window: 'ウインドウ',
		close: 'ウインドウを閉じる',
		help: 'ヘルプ',
		manual: 'WebLAV マニュアル',
		quit: 'WebLAV を終了'
	},
	en: {
		manualTitle: 'Manual - WebLAV',
		menus: {
			[APP_NAME]: ['About WebLAV', 'Hide WebLAV', 'Hide Others', 'Show All', 'Quit WebLAV'],
			Edit: [
				'Undo',
				'Redo',
				'Cut',
				'Copy',
				'Paste',
				'Select All',
				'Find...',
				'Find Next',
				'Find Previous',
				'Use Selection for Find'
			],
			View: ['Back', 'Forward', 'Reload Page', 'Actual Size', 'Zoom In', 'Zoom Out'],
			Window: ['Minimize', 'Zoom', 'Close Window'],
			Help: ['WebLAV Manual']
		},
		window: 'Window',
		close: 'Close Window',
		help: 'Help',
		manual: 'WebLAV Manual',
		quit: 'Quit WebLAV'
	}
};

function windowTitles(pid) {
	return jxa(
		`ObjC.import('ApplicationServices');
		const app = $.AXUIElementCreateApplication(args.pid);
		const ref = Ref();
		if ($.AXUIElementCopyAttributeValue(app, $('AXWindows'), ref) !== 0) return [];
		const windows = ObjC.castRefToObject(ref[0]);
		const titles = [];
		for (let i = 0; windows && i < windows.count; i++) {
			const title = Ref();
			if ($.AXUIElementCopyAttributeValue(windows.objectAtIndex(i), $('AXTitle'), title) === 0)
				titles.push(ObjC.unwrap(ObjC.castRefToObject(title[0])));
		}
		return titles;`,
		{ pid }
	);
}

const MAIN_MENU = `
${MAIN_MENU_PROCESS}
	const bar = process.menuBars[0];
`;

function readAppMenu(pid) {
	return jxa(
		`${MAIN_MENU}
		// 名前は一度にまとめて読む (項目ごとに name() を呼ぶと、名前の無い項目で落ちる)
		const titles = bar.menuBarItems.name();
		return titles.map((title, i) => {
			let items;
			try {
				items = bar.menuBarItems[i].menus[0].menuItems.name().map((name) => name || '');
			} catch (error) {
				items = ['<読めない: ' + error.message + '>'];
			}
			return { title, items };
		});`,
		{ pid }
	);
}

function assertInOrder(actual, expected) {
	let next = 0;
	for (const title of actual) if (title === expected[next]) next++;
	assert.equal(
		next,
		expected.length,
		`期待する順序: ${JSON.stringify(expected)}、実際: ${JSON.stringify(actual)}`
	);
}

scenario('初回のウィンドウ、アプリのメニュー、閉じて開き直す操作と終了', async (ctx) => {
	const tray = labelsFor(await preferredLanguage());
	const labels = tray === TRAY_LABELS.ja ? LABELS.ja : LABELS.en;
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { pid } = running;
	await waitFor(
		() => windowTitles(pid),
		(titles) => titles.length > 0,
		{
			label: '初回のウィンドウが出る'
		}
	);

	// 先頭はシステムの Apple のメニュー。アプリのメニューの題は束の名前 (CFBundleName) で出る
	// ウィンドウが出た直後は、メニューを読めないことがある
	const menus = (
		await waitFor(
			() =>
				readAppMenu(pid).catch((error) => ({
					error: String(error.stderr || error.message).slice(-300)
				})),
			(read) => Array.isArray(read),
			{ label: 'アプリのメニューを読める' }
		)
	).slice(1);
	assert.deepEqual(
		menus.map((menu) => menu.title),
		Object.keys(labels.menus)
	);
	for (const menu of menus) assertInOrder(menu.items, labels.menus[menu.title]);

	await pressAppMenuItem(pid, labels.help, labels.manual);
	await waitFor(
		() => windowTitles(pid),
		(titles) => titles.includes(labels.manualTitle),
		{
			label: 'マニュアルがウィンドウに出る'
		}
	);
	await pressAppMenuItem(pid, labels.window, labels.close);
	await waitFor(
		() => windowTitles(pid),
		(titles) => titles.length === 1,
		{ label: 'マニュアルが閉じる' }
	);
	await pressAppMenuItem(pid, labels.window, labels.close);
	await waitFor(
		() => windowTitles(pid),
		(titles) => titles.length === 0,
		{
			label: 'ウィンドウが閉じる'
		}
	);
	assert.ok((await weblavPids()).includes(pid), 'ウィンドウを閉じてもプロセスは動いている');
	await pressMenuItem(pid, tray.manual);
	await waitFor(
		() => windowTitles(pid),
		(titles) => titles.includes(labels.manualTitle),
		{
			label: 'トレイからマニュアルが開く'
		}
	);
	await pressAppMenuItem(pid, labels.window, labels.close);
	await waitFor(
		() => windowTitles(pid),
		(titles) => titles.length === 0,
		{ label: 'マニュアルが閉じる' }
	);
	assert.ok((await readMenu(pid)).some((item) => item.title === tray.appOpen));
	await pressMenuItem(pid, tray.appOpen);
	// 開き直すとサイトの先頭を読む。
	await waitFor(
		() => windowTitles(pid),
		(titles) => titles.length > 0,
		{
			label: 'トレイからウィンドウを開き直す'
		}
	);
	await pressAppMenuItem(pid, APP_NAME, labels.quit);
	await waitFor(
		() => weblavPids(),
		(pids) => !pids.includes(pid),
		{ label: '終了' }
	);
	await waitFor(readLog, (text) => text.includes('quit menu item selected'), {
		label: '終了のログが出る'
	});
});

scenario('閉じると終了するかを聞き、選んだ動きを次からは聞かずに使う', async (ctx) => {
	const { pid } = await ctx.launch({ openWindowOnLaunch: true, onClose: 'ask' });
	const tray = labelsFor(await preferredLanguage());
	const userMenu = { role: 'AXPopUpButton', name: os.userInfo().username };
	const keep = { role: 'AXButton', name: '実行を続ける' };
	const waitClosed = () =>
		waitFor(
			() => onScreenWindowCount(pid),
			(n) => n === 0,
			{ label: 'ウィンドウが閉じる' }
		);
	await waitElement(pid, userMenu);
	await pressAppMenuItem(pid, 'ウインドウ', 'ウインドウを閉じる');
	await waitElement(pid, keep);
	await press(pid, { role: 'AXCheckBox', name: '次回から確認しない' });
	await press(pid, { role: 'AXButton', name: 'キャンセル' });
	await waitFor(
		() => hasElement(pid, keep),
		(shown) => !shown,
		{ label: 'キャンセルでダイアログが閉じる' }
	);
	assert.equal(await onScreenWindowCount(pid), 1, 'キャンセルではウィンドウを閉じない');

	await pressAppMenuItem(pid, 'ウインドウ', 'ウインドウを閉じる');
	await waitElement(pid, keep);
	await press(pid, { role: 'AXCheckBox', name: '次回から確認しない' });
	await press(pid, keep);
	await waitClosed();
	assert.ok((await weblavPids()).includes(pid), '実行を続ける');
	await waitFor(
		() => fs.readFile(path.join(HOME, 'config.toml'), 'utf8'),
		(text) => text.includes('on_close = "keep"'),
		{ label: 'config.toml に選んだ動きが書かれる' }
	);

	await pressMenuItem(pid, tray.appOpen);
	await waitElement(pid, userMenu);
	await pressAppMenuItem(pid, 'ウインドウ', 'ウインドウを閉じる');
	await waitClosed();
});

scenario('ユーザーメニューの「WebLAV を終了」で終わる', async (ctx) => {
	const { pid } = await ctx.launch({ openWindowOnLaunch: true });
	await press(pid, { role: 'AXPopUpButton', name: os.userInfo().username });
	await press(pid, { role: 'AXMenuItem', name: 'WebLAV を終了' });
	await waitFor(weblavPids, (pids) => !pids.includes(pid), { label: '終了' });
});

scenario('2つのウィンドウを開いたままアプリのメニューから終了できる', async (ctx) => {
	const tray = labelsFor(await preferredLanguage());
	const labels = tray === TRAY_LABELS.ja ? LABELS.ja : LABELS.en;
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { pid } = running;
	await waitFor(
		() => windowTitles(pid),
		(titles) => titles.length === 1,
		{ label: '初回のウィンドウが出る' }
	);
	await pressAppMenuItem(pid, labels.help, labels.manual);
	await waitFor(
		() => windowTitles(pid),
		(titles) => titles.length === 2 && titles.includes(labels.manualTitle),
		{ label: '2つのウィンドウが出る' }
	);
	await pressAppMenuItem(pid, APP_NAME, labels.quit);
	await waitFor(weblavPids, (pids) => !pids.includes(pid), { label: '終了' });
});

scenario('しまったウィンドウをトレイから開くと入力が残る', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	await withShareWindow(ctx);

	const tray = labelsFor(await preferredLanguage());
	await press(running.pid, { role: 'AXPopUpButton', name: os.userInfo().username });
	await press(running.pid, { role: 'AXMenuItem', name: '管理ページ' });
	await press(running.pid, { role: 'AXLink', name: 'サイト設定' });
	ctx.defer(() => quit(running, { request: false }));
	await typeInto(running.pid, { role: 'AXTextField', name: 'サイト名' }, 'e2e-minimized');
	await pressAppMenuItem(running.pid, 'ウインドウ', 'しまう');
	await waitFor(
		() => onScreenWindowCount(running.pid),
		(n) => n === 0,
		{ label: 'ウィンドウをしまう' }
	);
	await pressMenuItem(running.pid, tray.appOpen);
	await waitFor(
		() => onScreenWindowCount(running.pid),
		(n) => n > 0,
		{ label: 'ウィンドウが戻る' }
	);
	await waitElement(
		running.pid,
		{ role: 'AXTextField', name: 'e2e-minimized', contains: true },
		{ label: '入力が残る' }
	);
});

scenario('表示メニューでページを拡大し、実際のサイズに戻す', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { shareName } = await withShareWindow(ctx);

	const heading = { role: 'AXHeading', name: shareName };
	const original = await elementFrame(running.pid, heading);
	await pressAppMenuItem(running.pid, '表示', '拡大');
	await waitFor(
		() => elementFrame(running.pid, heading),
		(size) => size.height > original.height,
		{ label: '見出しが大きくなる' }
	);
	await pressAppMenuItem(running.pid, '表示', '縮小');
	await waitFor(
		() => elementFrame(running.pid, heading),
		(size) => size.height === original.height,
		{ label: '縮小で元の大きさに戻る' }
	);
	await pressAppMenuItem(running.pid, '表示', '拡大');
	await waitFor(
		() => elementFrame(running.pid, heading),
		(size) => size.height > original.height,
		{ label: '再び拡大する' }
	);
	await pressAppMenuItem(running.pid, '表示', '実際のサイズ');
	await waitFor(
		() => elementFrame(running.pid, heading),
		(size) => size.height === original.height,
		{ label: '実際のサイズに戻る' }
	);
});

scenario('表示メニューの「戻る」「進む」で、ページの履歴を移る', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { shareName } = await withShareWindow(ctx);

	await press(running.pid, { role: 'AXLink', name: 'ホーム' });
	await waitElement(running.pid, { role: 'AXHeading', name: 'ホーム' });
	await pressAppMenuItem(running.pid, '表示', '戻る');
	await waitElement(running.pid, { role: 'AXHeading', name: shareName });
	await pressAppMenuItem(running.pid, '表示', '進む');
	await waitElement(running.pid, { role: 'AXHeading', name: 'ホーム' });
	await pressAppMenuItem(running.pid, '表示', '戻る');
	await waitElement(running.pid, { role: 'AXHeading', name: shareName });
});

scenario('編集メニューの「検索...」で検索バーが出て、Esc で閉じる', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	await withShareWindow(ctx);

	const field = { role: 'AXTextField', subrole: 'AXSearchField' };
	// 選択が無いときも検索に使用する操作で止まらない
	await pressAppMenuItem(running.pid, '編集', '選択部分を検索に使用');
	await pressAppMenuItem(running.pid, '編集', '検索...');
	await waitElement(running.pid, field, { label: '検索バーが出る' });
	await pressAppMenuItem(running.pid, '編集', '検索...');
	// メニューの操作はアプリのイベントの順番を待って効くので、2つ目が出るならその間を置いてから数える
	await new Promise((resolve) => setTimeout(resolve, 1_000));
	assert.equal(await countElements(running.pid, field), 1, '検索欄は1つだけ');
	await typeInto(running.pid, field, 'note', { replace: true });
	await waitElement(
		running.pid,
		{ role: 'AXTextField', subrole: 'AXSearchField', name: 'note' },
		{ label: '検索の語が入る' }
	);
	await waitFor(
		() => hasElement(running.pid, { role: 'AXStaticText', name: '0' }),
		(zero) => !zero,
		{ label: 'ページの中に見つかる' }
	);
	await pressKey(running.pid, 'escape');
	await waitFor(
		() => hasElement(running.pid, field),
		(shown) => !shown,
		{ label: '検索バーが閉じる' }
	);
});
