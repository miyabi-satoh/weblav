// 起動・再起動と macOS の終了要求を確認する。
import assert from 'node:assert/strict';
import {
	platform,
	onScreenWindowCount,
	preferredLanguage,
	pressMenuItem,
	reopenApp,
	requestTerminate,
	restartWith,
	menuBarIconCount,
	openApp,
	quit,
	readLog,
	sleep,
	waitFor,
	weblavPids
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { pressAppMenuItem, waitElement } from '../lib/macos-web.mjs';
import { TRAY_LABELS, labelsFor } from '../lib/tray-labels.mjs';
import { windowTitles } from './fixtures.mjs';

// 動いている間にもう一度起動したとき (src/single_instance.rs・src/main.rs)。`open -n` で別のプロセスとして起動した2つ目は、
// 何も開かずにすぐ終わる。ブラウザーではサインインさせないため (docs/access.md「このコンピューターのユーザー」)。
// ふだんの開き直しは、macOS が動いているほうに Reopen で知らせ、ウィンドウを開く (window.test.mjs の「開く・終わる経路」)

const ALREADY_RUNNING = 'another instance is already running';
// 既定のブラウザーで開くときは、必ずこれを記録する (src/tray/app_window/mod.rs の open_in_browser)
const OPENED = 'opening in the default browser';
const count = (text, needle) => text.split(needle).length - 1;

const { scenario } = defineScenarios(platform);

scenario('初めて開くと (設定ファイルが無く、前面に出す起動)、ウィンドウが開く', async (ctx) => {
	const running = await ctx.launch({ firstRun: true });
	await waitFor(
		() => windowTitles(running.pid),
		(titles) => titles.length > 0,
		{ label: 'ウィンドウが出る' }
	);
});

scenario('起動の理由が付いた起動でも、ウィンドウが開き、終了できる', async (ctx) => {
	const tray = labelsFor(await preferredLanguage());
	const running = await ctx.launch({ openWindowOnLaunch: true, reason: 'svit' });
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
		{ label: '終了' }
	);
});

scenario('ログイン項目からの起動ではウィンドウを開かず、メニューバーから開ける', async (ctx) => {
	const tray = labelsFor(await preferredLanguage());
	const running = await ctx.launch({ openWindowOnLaunch: true, reason: 'lgit' });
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

scenario('既存のデータがある起動でもウィンドウが開く', async (ctx) => {
	let running;
	running = await ctx.launch({ openWindowOnLaunch: true });
	await quit(running);
	running = await ctx.launch({ fresh: false });
	await waitFor(
		() => windowTitles(running.pid),
		(titles) => titles.length > 0,
		{ label: 'ウィンドウが出る' }
	);
});

scenario(
	'ウィンドウを開いているときに、終了の要求 (Dock の「終了」・ログアウト・更新) に応じて終わる',
	async (ctx) => {
		const serverStopped = async () => (await readLog()).match(/: server stopped$/gm)?.length ?? 0;
		const terminates = async () => {
			const before = await serverStopped();
			const pid = running.pid;
			await requestTerminate(pid);
			await waitFor(weblavPids, (pids) => !pids.includes(pid), {
				label: '終わる',
				timeout: 25_000
			});
			assert.ok((await serverStopped()) > before);
		};
		const running = await ctx.launch({ openWindowOnLaunch: true });
		await waitFor(
			() => windowTitles(running.pid),
			(titles) => titles.length > 0,
			{ label: 'ウィンドウが出る' }
		);
		await terminates();
	}
);

scenario(
	'メニューバーにだけいるときに、終了の要求 (ログアウト・更新) に応じて終わる',
	async (ctx) => {
		const serverStopped = async () => (await readLog()).match(/: server stopped$/gm)?.length ?? 0;
		const terminates = async () => {
			const before = await serverStopped();
			const pid = running.pid;
			await requestTerminate(pid);
			await waitFor(weblavPids, (pids) => !pids.includes(pid), {
				label: '終わる',
				timeout: 25_000
			});
			assert.ok((await serverStopped()) > before);
		};
		const running = await ctx.launch({});
		assert.equal(await onScreenWindowCount(running.pid), 0);
		await terminates();
	}
);

scenario('動いている間に Finder などから開き直すと、ウィンドウが開く', async (ctx) => {
	const running = await ctx.launch({});
	assert.equal(await onScreenWindowCount(running.pid), 0);
	const before = await weblavPids();
	const opened = await reopenApp();
	if (opened !== running.pid) {
		// 開き直しで新しい確かめ用の WebLAV が起動したら止める。前から動いていたものは止めない
		if (opened && !before.includes(opened)) await quit({ pid: opened });
		assert.fail(`動いているほう (${running.pid}) でなく、${opened} が開いた`);
	}
	await waitFor(
		() => windowTitles(running.pid),
		(titles) => titles.length > 0,
		{ label: 'ウィンドウが出る' }
	);
});

scenario(
	'動いている間にもう一度起動すると、2つ目はブラウザーを開かずにすぐ終わり、プロセスもメニューバーのアイコンも増えない',
	async (ctx) => {
		const running = await ctx.launch();
		const pidsBefore = await weblavPids();
		const logBefore = await readLog();
		const noticedBefore = count(logBefore, ALREADY_RUNNING);
		const openedBefore = count(logBefore, OPENED);

		await openApp();
		await waitFor(
			async () => count(await readLog(), ALREADY_RUNNING),
			(n) => n > noticedBefore,
			{ label: '2つ目が、動いているほうがあると気づく' }
		);
		// 常用の WebLAV が同じ間に起動・終了しても左右されないよう、新しく増えたプロセスだけを見る
		await waitFor(
			async () => (await weblavPids()).filter((pid) => !pidsBefore.includes(pid)),
			(added) => added.length === 0,
			{ label: '2つ目が終わる' }
		);
		assert.ok((await weblavPids()).includes(running.pid), '動いているほうは止まらない');
		// ブラウザーを開いた記録やアイコンが、終了後に遅れて出ないことを一定時間見る。
		await sleep(1000);
		assert.equal(count(await readLog(), OPENED), openedBefore, 'ブラウザーは開かない');
		assert.equal(await menuBarIconCount(running.pid), 1);
	}
);

scenario(
	'メニューバーの「再起動」で起動し直し、同じデータで応答し、閉じていたウィンドウは開かない',
	async (ctx) => {
		const labels = labelsFor(await preferredLanguage());
		// 設定のとおりなら開く形にして、閉じていたことが引き継がれるのを見る
		const running = await ctx.launch({ openWindowOnLaunch: true });
		await running.api.createAdmin();
		const titles = () => windowTitles(running.pid);
		await waitFor(titles, (windows) => windows.length === 1, { label: 'ウィンドウが出る' });
		// ウィンドウが出た直後は、アプリのメニューを読めないことがある
		await waitElement(running.pid, { role: 'AXLink', name: 'WebLAV' });
		const ja = labels === TRAY_LABELS.ja;
		await pressAppMenuItem(
			running.pid,
			ja ? 'ウインドウ' : 'Window',
			ja ? 'ウインドウを閉じる' : 'Close Window'
		);
		await waitFor(titles, (windows) => windows.length === 0, { label: 'ウィンドウが閉じる' });
		const next = await restartWith(running, () => pressMenuItem(running.pid, labels.restart));
		ctx.defer(() => quit(next));
		await next.api.login();
		await sleep(1000);
		assert.deepEqual(await windowTitles(next.pid), [], '閉じていたウィンドウは開かない');
	}
);

scenario('「終了」でプロセスが終わる', async (ctx) => {
	const labels = labelsFor(await preferredLanguage());
	const running = await ctx.launch();
	const { pid } = running;
	await pressMenuItem(pid, labels.quit);
	await waitFor(
		() => weblavPids(),
		(pids) => !pids.includes(pid),
		{ label: '終了' }
	);
});
