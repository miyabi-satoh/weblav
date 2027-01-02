// アプリのウィンドウと macOS のメニューを確認する。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import {
	countElements,
	elementFrame,
	frontWindowFrame,
	hasElement,
	placeFrontWindow,
	press,
	pressAppMenuItem,
	pressCommandKey,
	pressKey,
	readAppMenu,
	typeInto,
	waitElement
} from '../lib/macos-web.mjs';
import {
	platform,
	APP_NAME,
	onScreenWindowCount,
	pressMenuItem,
	readMenu,
	quit,
	logCount,
	readLog,
	weblavPids,
	sleep,
	waitExit,
	waitFor,
	restartWith
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import {
	inLanguageOf,
	CLOSE_WINDOW,
	USER_MENU,
	minimizeWindow,
	openSiteSettings,
	trayLabels,
	waitTitles,
	withShareWindow
} from './fixtures.mjs';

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
		...CLOSE_WINDOW.ja,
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
		...CLOSE_WINDOW.en,
		help: 'Help',
		manual: 'WebLAV Manual',
		quit: 'Quit WebLAV'
	}
};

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
	const tray = await trayLabels();
	const labels = inLanguageOf(tray, LABELS);
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { pid } = running;
	await waitTitles(pid, (titles) => titles.length > 0, '初回のウィンドウが出る');

	// 先頭はシステムの Apple のメニュー。アプリのメニューの題は束の名前 (CFBundleName) で出る
	// ウィンドウが出た直後は、メニューを読めないことがある
	const menus = (
		await waitFor(
			() => readAppMenu(pid),
			(read) => read.length > 1,
			{ label: 'アプリのメニューを読める' }
		)
	).slice(1);
	assert.deepEqual(
		menus.map((menu) => menu.title),
		Object.keys(labels.menus)
	);
	for (const menu of menus) assertInOrder(menu.items, labels.menus[menu.title]);

	await pressAppMenuItem(pid, labels.help, labels.manual);
	await waitTitles(
		pid,
		(titles) => titles.includes(labels.manualTitle),
		'マニュアルがウィンドウに出る'
	);
	await pressAppMenuItem(pid, labels.window, labels.close);
	await waitTitles(pid, (titles) => titles.length === 1, 'マニュアルが閉じる');
	await pressAppMenuItem(pid, labels.window, labels.close);
	await waitTitles(pid, (titles) => titles.length === 0, 'ウィンドウが閉じる');
	assert.ok((await weblavPids()).includes(pid), 'ウィンドウを閉じてもプロセスは動いている');
	await pressMenuItem(pid, tray.manual);
	await waitTitles(
		pid,
		(titles) => titles.includes(labels.manualTitle),
		'トレイからマニュアルが開く'
	);
	await pressAppMenuItem(pid, labels.window, labels.close);
	await waitTitles(pid, (titles) => titles.length === 0, 'マニュアルが閉じる');
	assert.ok((await readMenu(pid)).some((item) => item.title === tray.appOpen));
	await pressMenuItem(pid, tray.appOpen);
	// 開き直すとサイトの先頭を読む。
	await waitTitles(pid, (titles) => titles.length > 0, 'トレイからウィンドウを開き直す');
	await pressAppMenuItem(pid, APP_NAME, labels.quit);
	await waitExit(pid);
	await waitFor(readLog, (text) => text.includes('quit menu item selected'), {
		label: '終了のログが出る'
	});
});

scenario('ユーザーメニューの「WebLAV を終了」で終わる', async (ctx) => {
	const { pid } = await ctx.launch({ openWindowOnLaunch: true });
	await press(pid, USER_MENU);
	await press(pid, { role: 'AXMenuItem', name: 'WebLAV を終了' });
	await waitExit(pid);
});

scenario(
	'ユーザーメニューの「WebLAV を再起動」で起動し直し、開いていたウィンドウを開き直す',
	async (ctx) => {
		const tray = await trayLabels();
		// 設定のとおりなら開かない形にして、開いていたことが引き継がれるのを見る
		const running = await ctx.launch();
		await pressMenuItem(running.pid, tray.appOpen);
		await press(running.pid, USER_MENU);
		const next = await restartWith(running, () =>
			press(running.pid, { role: 'AXMenuItem', name: 'WebLAV を再起動' })
		);
		ctx.defer(() => quit(next));
		await waitTitles(next.pid, (titles) => titles.length === 1, 'ウィンドウを開き直す');
		await waitElement(next.pid, USER_MENU);
	}
);

scenario('閉じて開き直しても再起動しても、ウィンドウの大きさ・位置・拡大率が戻る', async (ctx) => {
	const tray = await trayLabels();
	const running = await ctx.launch({ openWindowOnLaunch: true });
	await waitElement(running.pid, USER_MENU);
	// VM の画面 (1024×768) で、30 ずらして開く2つ目も Dock に掛からない高さ。掛かると、macOS が出すときに上へずらす
	const place = { x: 120, y: 90, width: 820, height: 560 };
	await placeFrontWindow(running.pid, place);
	// 拡大率は、いつも見えているボタンの高さで見る
	const original = await elementFrame(running.pid, USER_MENU);
	await pressAppMenuItem(running.pid, '表示', '拡大');
	const zoomed = await waitFor(
		() => elementFrame(running.pid, USER_MENU),
		(size) => size.height > original.height,
		{ label: 'ボタンが大きくなる' }
	);
	assert.deepEqual(await frontWindowFrame(running.pid), place);

	const assertRestored = async (pid, when) => {
		await waitElement(pid, USER_MENU);
		assert.deepEqual(await frontWindowFrame(pid), place, `${when}、大きさと位置が戻る`);
		await waitFor(
			() => elementFrame(pid, USER_MENU),
			(size) => size.height === zoomed.height,
			{ label: `${when}、拡大率が戻る` }
		);
	};
	await pressAppMenuItem(running.pid, CLOSE_WINDOW.ja.window, CLOSE_WINDOW.ja.close);
	await waitTitles(running.pid, (titles) => titles.length === 0, 'ウィンドウが閉じる');
	await pressMenuItem(running.pid, tray.appOpen);
	await assertRestored(running.pid, '閉じて開き直すと');

	// 2つ目は、同じ大きさで少しずらして開く。それを控えて、次に開く位置がずれないことも見る
	await pressAppMenuItem(running.pid, 'ヘルプ', 'WebLAV マニュアル');
	await waitFor(
		() => frontWindowFrame(running.pid),
		(frame) => JSON.stringify(frame) === JSON.stringify({ ...place, x: 150, y: 120 }),
		{ label: '2つ目が、同じ大きさで少しずれて出る' }
	);
	await pressAppMenuItem(running.pid, CLOSE_WINDOW.ja.window, CLOSE_WINDOW.ja.close);
	await waitTitles(running.pid, (titles) => titles.length === 1, 'マニュアルが閉じる');

	const next = await restartWith(running, async () => {
		await press(running.pid, USER_MENU);
		await press(running.pid, { role: 'AXMenuItem', name: 'WebLAV を再起動' });
	});
	ctx.defer(() => quit(next));
	await assertRestored(next.pid, '再起動すると');
	await pressAppMenuItem(next.pid, '表示', '実際のサイズ');
	await waitFor(
		() => elementFrame(next.pid, USER_MENU),
		(size) => size.height === original.height,
		{ label: '実際のサイズは、戻した拡大率でなく 100% になる' }
	);
});

scenario('2つのウィンドウを開いたままアプリのメニューから終了できる', async (ctx) => {
	const tray = await trayLabels();
	const labels = inLanguageOf(tray, LABELS);
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { pid } = running;
	await waitTitles(pid, (titles) => titles.length === 1, '初回のウィンドウが出る');
	await pressAppMenuItem(pid, labels.help, labels.manual);
	await waitTitles(
		pid,
		(titles) => titles.length === 2 && titles.includes(labels.manualTitle),
		'2つのウィンドウが出る'
	);
	await pressAppMenuItem(pid, APP_NAME, labels.quit);
	await waitExit(pid);
});

scenario('しまったウィンドウをトレイから開くと入力が残る', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	await withShareWindow(ctx);

	const tray = await trayLabels();
	await openSiteSettings(running);
	ctx.defer(() => quit(running, { request: false }));
	await typeInto(running.pid, { role: 'AXTextField', name: 'サイト名' }, 'e2e-minimized');
	await minimizeWindow(running.pid);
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

scenario('表示メニューと ⌘+・⌘= でページを拡大し、実際のサイズに戻す', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { shareName } = await withShareWindow(ctx);

	const view = (await readAppMenu(running.pid)).find((menu) => menu.title === '表示');
	assert.equal(
		view.items.filter((title) => title === '拡大').length,
		1,
		'⌘= を受けるだけの項目は見えない'
	);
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
	for (const key of ['+', '=']) {
		await pressCommandKey(running.pid, key);
		await waitFor(
			() => elementFrame(running.pid, heading),
			(size) => size.height > original.height,
			{ label: `⌘${key} で拡大する` }
		);
		await pressAppMenuItem(running.pid, '表示', '実際のサイズ');
		await waitFor(
			() => elementFrame(running.pid, heading),
			(size) => size.height === original.height,
			{ label: '実際のサイズに戻る' }
		);
	}
});

scenario(
	'ページを動かすプロセスが落ちると自動で読み直し、続けて落ちると案内を出して、ホームにも元のページにも戻れる',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { shareName } = await withShareWindow(ctx);
		const heading = { role: 'AXHeading', name: shareName };
		const notice = { role: 'AXHeading', name: 'このページを表示できません' };
		let crashes = 0;
		let notices = 0;
		const crash = async () => {
			crashes += 1;
			// VM の中なので、WebKit を使うほかのアプリのものまで止めてよい
			spawnSync('pkill', ['-9', '-f', 'com.apple.WebKit.WebContent']);
			await waitFor(
				() => logCount('the page process of an app window ended unexpectedly'),
				(n) => n === crashes,
				{ label: `${crashes} 回目に落ちた知らせが届く` }
			);
		};
		// 前に落ちてから間があくと、また自動で読み直すので、1回とは限らない
		const crashUntilNotice = async () => {
			for (let count = 0; count < 3; count++) {
				await crash();
				const stopped = await logCount(
					'the page process of an app window ended unexpectedly',
					'reload=false'
				);
				if (stopped > notices) {
					notices = stopped;
					await waitElement(running.pid, notice);
					return;
				}
				await waitElement(running.pid, heading, { label: '自動で読み直す' });
			}
			assert.fail('続けて落ちても案内が出ない');
		};
		for (const count of [1, 2]) {
			await crash();
			await waitElement(running.pid, heading, { label: `${count} 回目は自動で読み直す` });
		}
		await crashUntilNotice();
		// 遅れて読み直さないことを一定時間見る
		await sleep(3000);
		assert.ok(await hasElement(running.pid, notice), '続けて落ちるときは、読み直し続けない');
		await press(running.pid, { role: 'AXLink', name: 'ホームに戻る' });
		await waitElement(running.pid, { role: 'AXHeading', name: 'ホーム' });
		await pressAppMenuItem(running.pid, '表示', '戻る');
		await waitElement(running.pid, heading, { label: 'ホームから元のページに戻る' });

		await crashUntilNotice();
		await press(running.pid, { role: 'AXLink', name: '再読み込み' });
		await waitElement(running.pid, heading, { label: '「再読み込み」で戻る' });

		await crashUntilNotice();
		await pressCommandKey(running.pid, 'r');
		await waitElement(running.pid, heading, { label: '⌘R で戻る' });
	}
);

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
	await sleep(1000);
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
