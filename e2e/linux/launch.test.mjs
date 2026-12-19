// 起動の仕方ごとの、ウィンドウの出方 (src/main.rs・src/single_instance.rs)。どの開き方でも、ブラウザーは開かない
// (ブラウザーは、開いた URL を書くだけの代わりにしてある。→ lib/linux.mjs)
import assert from 'node:assert/strict';
import {
	appWindows,
	openedUrls,
	sleep,
	startApp,
	trayIconCount,
	waitFor,
	weblavPids,
	platform
} from '../lib/linux.mjs';
import { defineScenarios } from '../lib/scenario.mjs';

const { scenario } = defineScenarios(platform);

/** もう一度起動し、2つ目が終わるまで待つ */
async function startSecond(ctx, options) {
	const second = startApp(options);
	ctx.defer(async () => {
		if (!(await weblavPids()).includes(second)) return;
		try {
			process.kill(second, 'SIGTERM');
		} catch (error) {
			// 見た直後に自分で終わった
			if (error.code !== 'ESRCH') throw error;
		}
	});
	await waitFor(
		() => weblavPids(),
		(pids) => !pids.includes(second),
		{ label: '2つ目が終わる' }
	);
}

scenario('初めて開くと (設定ファイルが無い起動)、ウィンドウが開く', async (ctx) => {
	await ctx.launch({ firstRun: true });
	await waitFor(appWindows, (windows) => windows.length === 1, { label: 'ウィンドウが出る' });
	assert.deepEqual(await openedUrls(), []);
});

scenario('ログイン時の自動の起動では、ウィンドウを開かない', async (ctx) => {
	await ctx.launch({ openWindowOnLaunch: true, background: true });
	// 開くならこの間に出る
	await sleep(3000);
	assert.deepEqual(await appWindows(), []);
});

scenario(
	'動いている間にもう一度起動すると、動いているほうのウィンドウが出て、プロセスもトレイのアイコンも増えない',
	async (ctx) => {
		const running = await ctx.launch();
		const pidsBefore = await weblavPids();
		assert.deepEqual(await appWindows(), []);

		await startSecond(ctx);
		await waitFor(appWindows, (windows) => windows.length === 1, { label: 'ウィンドウが出る' });
		await startSecond(ctx);
		assert.equal((await appWindows()).length, 1, '出ているウィンドウを使う');
		assert.deepEqual(await openedUrls(), [], 'ブラウザーは開かない');
		assert.deepEqual(await weblavPids(), pidsBefore, '動いているほうは止まらず、ほかに増えない');
		// 終わったあとにアイコンが残らないことも見る
		await sleep(1000);
		assert.equal(await trayIconCount(running.pid), 1);
	}
);

scenario('動いている間に自動の起動が重なっても、ウィンドウを開かない', async (ctx) => {
	await ctx.launch();
	await startSecond(ctx, { background: true });
	await sleep(2000);
	assert.deepEqual(await appWindows(), []);
});
