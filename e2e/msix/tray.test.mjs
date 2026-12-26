import assert from 'node:assert/strict';
import {
	PORT,
	STARTUP_TASK_STATE,
	appWindows,
	closeWindow,
	occupyPort,
	openApp,
	packagePids,
	platform,
	quit,
	readLog,
	readStartupTaskState,
	sleep,
	uiLanguageId,
	waitFor,
	waitRestarted,
	writeStartupTaskState
} from '../lib/windows.mjs';
import { waitApi } from '../lib/common.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import {
	clearTrayGhosts,
	clickTrayMenuItem,
	closeLeftoverTrayMenu,
	closeTrayMenu,
	closeTrayOverflow,
	countTrayIcons,
	openTrayMenu,
	readTrayMenu
} from '../lib/windows-tray.mjs';
import { labelsForLangId } from '../lib/tray-labels.mjs';

// システムトレイ (src/tray/)・サインイン時に起動 (src/tray/login_item.rs の StartupTask)・多重起動 (src/single_instance.rs)。
// 文言は OS の表示言語で出る。メニューの項目は本物のマウスで押す

// 2つ目の起動が、動いているほうにウィンドウを出させたときのログ (src/tray/mod.rs の show_running_window)
const SHOWN = 'asked the running instance to show its window';
const count = (text, needle) => text.split(needle).length - 1;
const texts = (items) => items.map((item) => (item.separator ? '' : item.text));

/** メニューを出して読み、閉じる */
async function menuOnce(pid) {
	const { hwnd } = await openTrayMenu(pid);
	try {
		return await readTrayMenu(hwnd);
	} finally {
		await closeTrayMenu(pid);
	}
}

/**
 * 読んだメニューが `ok` を満たすまで、出し直して読む。メニューの中身は、アイコンを押した後に
 * 替わり、出ている間には替わらないことがあるため
 */
function menuUntil(pid, ok, label) {
	return waitFor(() => menuOnce(pid), ok, { label, timeout: 20_000, interval: 500 });
}

/**
 * アイコンが1つだけ出ていることを見る。「非表示のアイコン」を開いた直後は中身がまだ読めず 0 になることがあるので、
 * 0 の間だけ待つ。2つ以上なら、待たずに落とす
 */
async function assertOneIcon() {
	const icons = await waitFor(countTrayIcons, (n) => n > 0, { label: 'トレイのアイコンが読める' });
	assert.equal(icons, 1);
}

const { scenario } = defineScenarios(platform);

/**
 * 起動し、後片付けで、出したままのメニューと「非表示のアイコン」を閉じる (落ちたテストが開いたまま残すと、
 * 次のテストの操作が狂うため)。返すのは、OS の表示言語の文言と動いているもの
 */
async function launchTray(ctx, options) {
	const labels = labelsForLangId(await uiLanguageId());
	// 前のテストが強制終了した WebLAV のアイコンが残っていると、新しいものの代わりにそれを押してしまう
	await clearTrayGhosts();
	const running = await ctx.launch(options);
	ctx.defer(() => closeTrayOverflow());
	ctx.defer(() => closeLeftoverTrayMenu(running.pid));
	return { labels, running };
}

scenario('メニューは OS の表示言語で出て、「サインイン時に起動」は初めオフ', async (ctx) => {
	const { labels, running } = await launchTray(ctx);
	const items = await menuUntil(
		running.pid,
		(found) => texts(found).includes(labels.signInItem),
		'「サインイン時に起動」が出る'
	);
	assert.deepEqual(texts(items), [
		labels.appOpen,
		labels.manual,
		'',
		labels.language,
		labels.signInItem,
		'',
		labels.restart,
		labels.quit
	]);
	assert.equal(items.find((item) => item.text === labels.signInItem).checked, false);
});

scenario('アイコンは1つだけ出る', async (ctx) => {
	const { running } = await launchTray(ctx);
	await menuOnce(running.pid);
	await assertOneIcon();
});

scenario(
	'設定のポートが使われていると次の番号で動き、メニューの先頭に押せない項目でそう出て、ポートを変えると消える',
	async (ctx) => {
		const configured = PORT + 10;
		const blocker = await occupyPort(configured);
		ctx.defer(() => blocker.kill());
		const { labels, running } = await launchTray(ctx, { port: configured });
		assert.equal(running.port, configured + 1);
		const items = await menuOnce(running.pid);
		assert.equal(items[0].text, labels.portMoved(configured, configured + 1));
		assert.equal(items[0].enabled, false, 'ポートの知らせは押せない');
		assert.equal(items[1].separator, true, '知らせの下に区切りがある');
		// 動いている間にポートを変えると、新しいポートでも応答し、知らせは消える
		await running.api.createAdmin();
		await running.api.changePort(configured + 2);
		await waitApi(configured + 2);
		assert.equal(await running.api.status('GET', '/password-policy'), 200, '前のポートでも開ける');
		await menuUntil(
			running.pid,
			(menu) => menu[0].text === labels.appOpen,
			'ポートの知らせと区切りが消える'
		);
	}
);

scenario(
	'「サインイン時に起動」を押すと StartupTask が切り替わり、チェックが付け外しされる',
	async (ctx) => {
		const { labels, running } = await launchTray(ctx);
		const initial = await menuUntil(
			running.pid,
			(items) => items.some((item) => item.text === labels.signInItem),
			'「サインイン時に起動」が出る'
		);
		const wasOn = initial.find((item) => item.text === labels.signInItem).checked;
		for (const expectOn of [!wasOn, wasOn]) {
			const { hwnd } = await openTrayMenu(running.pid);
			await clickTrayMenuItem(hwnd, labels.signInItem);
			await waitFor(
				() => readStartupTaskState(running.pkg),
				(state) => state === (expectOn ? STARTUP_TASK_STATE.enabled : STARTUP_TASK_STATE.disabled),
				{ label: `StartupTask が${expectOn ? '有効' : '無効'}になる` }
			);
			await menuUntil(
				running.pid,
				(items) => items.find((item) => item.text === labels.signInItem)?.checked === expectOn,
				`チェックが${expectOn ? '付く' : '外れる'}`
			);
		}
	}
);

scenario(
	'「設定」のスタートアップ アプリで止めると、項目が押せなくなり、止められている旨が付く',
	async (ctx) => {
		const { labels, running } = await launchTray(ctx);
		const { pkg } = running;
		await writeStartupTaskState(pkg, STARTUP_TASK_STATE.disabledByUser);
		ctx.defer(() => writeStartupTaskState(pkg, STARTUP_TASK_STATE.disabled));
		// アプリはメニューを開くたびに状態を読み直し、出ているメニューの上で文言・押せるか・チェックの順に書き換える
		// (src/tray/controls.rs の show_login_state)。文言だけで待つと、書き換えの途中 (文言は替わり、まだ押せる) を
		// 読むことがある (VM の win11-26h2 で起きた)。書き換え終えた形になるまで待ち、ならないままなら待ちの期限で落とす
		await menuUntil(
			running.pid,
			(found) =>
				found.some(
					(item) => item.text === labels.signInItemLocked && !item.enabled && !item.checked
				),
			'止められている旨が出て、押せず、チェックが外れる'
		);
	}
);

scenario('動いている間にもう一度起動しても、プロセスもアイコンも増えない', async (ctx) => {
	const { running } = await launchTray(ctx);
	const { pkg } = running;
	const shownBefore = count(await readLog(pkg), SHOWN);
	await openApp(pkg);
	await waitFor(
		() => readLog(pkg),
		(text) => count(text, SHOWN) > shownBefore,
		{ label: '2つ目が、動いているほうにウィンドウを出させる', timeout: 30_000 }
	);
	await waitFor(
		() => packagePids(pkg),
		(pids) => pids.length === 1 && pids[0] === running.pid,
		{ label: '2つ目が終わり、動いているほうは残る' }
	);
	// 終わったあとにアイコンが残らないことも見る
	await sleep(1000);
	await assertOneIcon();
});

scenario(
	'トレイの「再起動」で起動し直し、同じデータで応答し、閉じていたウィンドウは開かない',
	async (ctx) => {
		// 設定のとおりなら開く形にして、閉じていたことが引き継がれるのを見る
		const { labels, running } = await launchTray(ctx, { openWindowOnLaunch: true });
		await running.api.createAdmin();
		const windows = () => appWindows(running.pid);
		const [window] = await waitFor(windows, (list) => list.length === 1, {
			label: 'ウィンドウが出る',
			timeout: 20_000
		});
		await closeWindow(window.hwnd);
		await waitFor(windows, (list) => list.length === 0, { label: 'ウィンドウが閉じる' });
		const { hwnd } = await openTrayMenu(running.pid);
		await clickTrayMenuItem(hwnd, labels.restart);
		// パッケージの外で動くと、データが見つからず、ログインできない
		const next = await waitRestarted(running);
		ctx.defer(() => quit(next));
		await next.api.login();
		await waitFor(countTrayIcons, (n) => n === 1, { label: 'アイコンが出て、前のものは残らない' });
		await menuOnce(next.pid);
		// ウィンドウを作り始めると、表示より先に書かれる。前のプロセスの1回だけのはず
		assert.equal(count(await readLog(next.pkg), 'app window placed'), 1);
		assert.deepEqual(await appWindows(next.pid), [], '閉じていたウィンドウは開かない');
	}
);

scenario('「終了」でプロセスが終わる', async (ctx) => {
	const { labels, running } = await launchTray(ctx);
	const { hwnd } = await openTrayMenu(running.pid);
	await clickTrayMenuItem(hwnd, labels.quit);
	await waitFor(
		() => packagePids(running.pkg),
		(pids) => pids.length === 0,
		{ label: '終了', timeout: 20_000 }
	);
});
