import test from 'node:test';
import assert from 'node:assert/strict';
import {
	jxa,
	launch,
	onScreenWindowCount,
	preferredLanguage,
	pressMenuItem,
	quit,
	readLog,
	readMenu,
	reopenApp,
	requestTerminate,
	sleep,
	waitFor,
	weblavPids
} from '../lib/macos.mjs';
import { TRAY_LABELS, labelsFor } from '../lib/tray-labels.mjs';

// 文言は src/tray/app_window.rs の install_menu と、各ページの title に合わせる。
const LABELS = {
	ja: {
		manualTitle: 'マニュアル - WebLAV',
		menus: {
			WebLAV: ['WebLAV について', 'WebLAV を隠す', 'ほかを隠す', 'すべてを表示', 'WebLAV を終了'],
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
			WebLAV: ['About WebLAV', 'Hide WebLAV', 'Hide Others', 'Show All', 'Quit WebLAV'],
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
	const process = Application('System Events').processes.whose({ unixId: args.pid })[0];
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

function pressAppMenuItem(pid, menu, title) {
	return jxa(
		`${MAIN_MENU}
		bar.menuBarItems.byName(args.menu).menus[0].menuItems.byName(args.title).click();`,
		{ pid, menu, title }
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

test.describe('macOS: アプリウィンドウ', () => {
	let running;

	test.after(async () => {
		await quit(running);
	});

	test('初回のウィンドウ、アプリのメニュー、閉じて開き直す操作と終了', async () => {
		const tray = labelsFor(await preferredLanguage());
		const labels = tray === TRAY_LABELS.ja ? LABELS.ja : LABELS.en;
		running = await launch({ openSetupOnLaunch: true });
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
		await pressAppMenuItem(pid, 'WebLAV', labels.quit);
		await waitFor(
			() => weblavPids(),
			(pids) => !pids.includes(pid),
			{ label: '終了する' }
		);
		await waitFor(readLog, (text) => text.includes('quit menu item selected'), {
			label: '終了のログが出る'
		});
		running = null;
	});
	test('2つのウィンドウを開いたままアプリのメニューから終了できる', async () => {
		const tray = labelsFor(await preferredLanguage());
		const labels = tray === TRAY_LABELS.ja ? LABELS.ja : LABELS.en;
		running = await launch({ openSetupOnLaunch: true });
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
		await pressAppMenuItem(pid, 'WebLAV', labels.quit);
		await waitFor(weblavPids, (pids) => !pids.includes(pid), { label: '終了する' });
		running = null;
	});
	test('既存のデータがある起動でもウィンドウが開く', async () => {
		running = await launch({ fresh: false, openSetupOnLaunch: true });
		await waitFor(
			() => windowTitles(running.pid),
			(titles) => titles.length > 0,
			{ label: 'ウィンドウが出る' }
		);
	});

	// Dock やログイン項目から開くと、起動の Apple event に起動の理由 (prdt) が付く。`open` では付かないので、
	// 付けて起動し、理由を読む所 (src/tray/embedded.rs の launched_as_login_item) を通す
	test('起動の理由が付いた起動でも、ウィンドウが開き、終了できる', async () => {
		const tray = labelsFor(await preferredLanguage());
		running = await launch({ fresh: false, openSetupOnLaunch: true, reason: 'svit' });
		const { pid } = running;
		await waitFor(
			() => windowTitles(pid),
			(titles) => titles.length > 0,
			{ label: 'ウィンドウが出る' }
		);
		await pressMenuItem(pid, tray.quit);
		await waitFor(
			() => weblavPids(),
			(pids) => !pids.includes(pid),
			{ label: '終了する' }
		);
		running = null;
	});

	test('ログイン項目からの起動ではウィンドウを開かず、メニューバーから開ける', async () => {
		const tray = labelsFor(await preferredLanguage());
		running = await launch({ fresh: false, openSetupOnLaunch: true, reason: 'lgit' });
		const { pid } = running;
		// 開くならこの間に出る (上の試験では、起動を待つ間に出ている)
		await sleep(3000);
		assert.equal(await onScreenWindowCount(pid), 0);
		await pressMenuItem(pid, tray.appOpen);
		await waitFor(
			() => windowTitles(pid),
			(titles) => titles.length > 0,
			{ label: 'ウィンドウが出る' }
		);
	});
});

// 利用者が開く・閉じるときに通る経路 (src/tray/embedded.rs)。ほかの確かめは、確かめ用の設定を書いてから
// 前面に出さずに起動し、終わるときもプロセスを止めるので、ここで利用者と同じ経路を通す
test.describe('macOS: 開く・終わる経路', () => {
	let running;
	// 異常停止のログ (the server stopped unexpectedly) と区別するため、行の終わりまでで数える
	const serverStopped = async () => (await readLog()).match(/: server stopped$/gm)?.length ?? 0;
	// 終了の要求に応じて、サーバーを止めきってから終わる
	const terminates = async () => {
		const stoppedBefore = await serverStopped();
		await requestTerminate(running.pid);
		const { pid } = running;
		// サーバーを止めるのに最も長くて16秒かかる (src/server.rs の SHUTDOWN_GRACE など)
		await waitFor(weblavPids, (pids) => !pids.includes(pid), { label: '終わる', timeout: 25_000 });
		running = null;
		assert.ok((await serverStopped()) > stoppedBefore, 'サーバーを止めきってから終わる');
	};

	test.after(async () => {
		await quit(running);
	});

	test('初めて開くと (設定ファイルが無く、前面に出す起動)、ウィンドウが開く', async () => {
		running = await launch({ firstRun: true });
		await waitFor(
			() => windowTitles(running.pid),
			(titles) => titles.length > 0,
			{ label: 'ウィンドウが出る' }
		);
	});

	test('ウィンドウを開いているときに、終了の要求 (Dock の「終了」・ログアウト・更新) に応じて終わる', async () => {
		running = await launch({ fresh: false, openSetupOnLaunch: true });
		await waitFor(
			() => windowTitles(running.pid),
			(titles) => titles.length > 0,
			{ label: 'ウィンドウが出る' }
		);
		await terminates();
	});

	test('メニューバーにだけいるときに、終了の要求 (ログアウト・更新) に応じて終わる', async () => {
		running = await launch({ fresh: false });
		assert.equal(await onScreenWindowCount(running.pid), 0);
		await terminates();
	});

	test('動いている間に Finder などから開き直すと、ウィンドウが開く', async (t) => {
		running = await launch({ fresh: false });
		if ((await weblavPids()).some((pid) => pid !== running.pid)) {
			t.skip('ほかの WebLAV が動いていると、開き直しがどちらに届くか決まらない');
			return;
		}
		assert.equal(await onScreenWindowCount(running.pid), 0);
		const before = await weblavPids();
		const opened = await reopenApp();
		if (opened !== running.pid) {
			// 開き直しが新しいプロセスを起こすと、それは確かめ用の置き場でなく本物のデータで動くので止める。
			// 前から動いていたもの (後から起動した常用の WebLAV) は止めない
			if (opened && !before.includes(opened)) await quit({ pid: opened });
			assert.fail(`動いているほう (${running.pid}) でなく、${opened} が開いた`);
		}
		await waitFor(
			() => windowTitles(running.pid),
			(titles) => titles.length > 0,
			{ label: 'ウィンドウが出る' }
		);
	});
});
