// ウィンドウ内の動画再生と全画面表示を確認する。
import assert from 'node:assert/strict';
import { press, pressAppMenuItem, waitElement } from '../lib/macos-web.mjs';
import {
	platform,
	jxa,
	preferredLanguage,
	pressMenuItem,
	sleep,
	weblavPids,
	waitFor
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { labelsFor } from '../lib/tray-labels.mjs';
import { withShareWindow, windowActions } from './fixtures.mjs';

const { scenario } = defineScenarios(platform);

scenario('動画は再生でき、全画面表示に入って戻れる', async (ctx) => {
	const running = await ctx.launch({ openSetupOnLaunch: true });
	const { shareName } = await withShareWindow(ctx, { video: true });

	await press(running.pid, { role: 'AXLink', name: 'clip.mp4', contains: true });
	await press(running.pid, { role: 'AXButton', name: '再生' });
	await waitElement(running.pid, { role: 'AXStaticText', name: '0:01' }, { label: '再生が進む' });
	await press(running.pid, { role: 'AXButton', name: '全画面表示' });
	await waitElement(
		running.pid,
		{ role: 'AXButton', name: '全画面表示を終了' },
		{ label: '全画面表示に入る' }
	);
	await press(running.pid, { role: 'AXButton', name: '全画面表示を終了' });
	await waitElement(
		running.pid,
		{ role: 'AXButton', name: '全画面表示' },
		{ label: '全画面表示から戻る' }
	);
	await press(running.pid, { role: 'AXButton', name: '閉じる' });
	await waitElement(running.pid, { role: 'AXHeading', name: shareName });
});

scenario('ウィンドウをしまっている間も、動画の再生は続く', async (ctx) => {
	const running = await ctx.launch({ openSetupOnLaunch: true });
	const { shareName } = await withShareWindow(ctx, { video: true });

	await press(running.pid, { role: 'AXLink', name: 'clip.mp4', contains: true });
	await press(running.pid, { role: 'AXButton', name: '再生' });
	await waitElement(running.pid, { role: 'AXStaticText', name: '0:01' }, { label: '再生が進む' });
	await pressAppMenuItem(running.pid, 'ウインドウ', 'しまう');
	// しまっている間の再生時間を測る。
	await sleep(6000);
	await jxa(
		`const process = Application('System Events').processes.whose({ unixId: args.pid })[0];
		process.windows[0].attributes['AXMinimized'].value = false;`,
		{ pid: running.pid }
	);
	await waitElement(
		running.pid,
		{ role: 'AXStaticText', pattern: '^0:(0[6-9]|[1-2][0-9])$' },
		{ label: 'しまっていた間も再生が進んでいる', timeout: 5000 }
	);
	await press(running.pid, { role: 'AXButton', name: '閉じる' });
	await waitElement(running.pid, { role: 'AXHeading', name: shareName });
});

scenario('動画の再生中も終了は5秒以内に終わる', async (ctx) => {
	const running = await ctx.launch({ openSetupOnLaunch: true });
	await withShareWindow(ctx, { video: true });
	const { windowCount } = windowActions(running);
	const tray = labelsFor(await preferredLanguage());
	if ((await windowCount()) === 0) await pressMenuItem(running.pid, tray.appOpen);
	await waitFor(windowCount, (n) => n > 0, { label: 'ウィンドウが開く' });
	await press(running.pid, { role: 'AXLink', name: 'clip.mp4', contains: true });
	await press(running.pid, { role: 'AXButton', name: '再生' });
	await waitElement(running.pid, { role: 'AXStaticText', name: '0:01' }, { label: '再生が進む' });
	const started = Date.now();
	await pressMenuItem(running.pid, tray.quit);
	await waitFor(weblavPids, (pids) => !pids.includes(running.pid), {
		label: '5秒以内に終了する',
		timeout: 5000
	});
	assert.ok(Date.now() - started < 5000);
});
