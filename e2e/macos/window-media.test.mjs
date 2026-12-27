// ウィンドウ内の動画再生と全画面表示を確認する。
import assert from 'node:assert/strict';
import { MAIN_MENU_PROCESS } from '../lib/macos-jxa.mjs';
import {
	describeWindow,
	press,
	pressAppMenuItem,
	settleWindowSize,
	waitElement
} from '../lib/macos-web.mjs';
import {
	platform,
	jxa,
	preferredLanguage,
	pressMenuItem,
	sleep,
	waitExit,
	waitFor
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { labelsFor } from '../lib/tray-labels.mjs';
import { withShareWindow, windowActions } from './fixtures.mjs';

const { scenario } = defineScenarios(platform);

// 再生位置が 0:01 以降になった表示。読み取りが遅れても見逃さないよう、ちょうどの秒では待たない。動画は 0:30 まで
const PLAYED = { role: 'AXStaticText', pattern: '^0:(0[1-9]|[1-2][0-9])$' };
const CLIP_SECONDS = 30;

/** 再生位置 (秒。シークバーのすぐ前の表示) と、読み始め・読み終わりの時刻。表示が無ければ position は null */
async function readPosition(pid) {
	const startedAt = Date.now();
	const lines = (await describeWindow(pid)).map((line) => line.trim());
	const slider = lines.findIndex((line) => line.startsWith('AXSlider 再生位置'));
	const shown = /^AXStaticText (\d+):(\d\d)$/.exec(lines[slider - 1] ?? '');
	const position = shown ? Number(shown[1]) * 60 + Number(shown[2]) : null;
	return { position, startedAt, endedAt: Date.now() };
}

scenario('動画は再生でき、全画面表示に入って戻れる', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { shareName } = await withShareWindow(ctx, { video: true });

	await press(running.pid, { role: 'AXLink', name: 'clip.mp4', contains: true });
	await press(running.pid, { role: 'AXButton', name: '再生' });
	await waitElement(running.pid, PLAYED, { label: '再生が進む' });
	await press(running.pid, { role: 'AXButton', name: '全画面表示' });
	await waitElement(
		running.pid,
		{ role: 'AXButton', name: '全画面表示を終了' },
		{ label: '全画面表示に入る' }
	);
	await settleWindowSize(running.pid);
	await press(running.pid, { role: 'AXButton', name: '全画面表示を終了' });
	await waitElement(
		running.pid,
		{ role: 'AXButton', name: '全画面表示' },
		{ label: '全画面表示から戻る' }
	);
	await settleWindowSize(running.pid);
	await press(running.pid, { role: 'AXButton', name: '閉じる' });
	await waitElement(running.pid, { role: 'AXHeading', name: shareName });
});

scenario('ウィンドウをしまっている間も、動画の再生は続く', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { shareName } = await withShareWindow(ctx, { video: true });

	await press(running.pid, { role: 'AXLink', name: 'clip.mp4', contains: true });
	await press(running.pid, { role: 'AXButton', name: '再生' });
	await waitElement(running.pid, PLAYED, { label: '再生が進む' });
	// 読み取りにかかった時間は、しまっていなかった時間に数える。遅かったら読み直す
	let before = await readPosition(running.pid);
	for (
		let i = 0;
		i < 3 && (before.position === null || before.endedAt - before.startedAt > 2500);
		i++
	)
		before = await readPosition(running.pid);
	assert.ok(before.position !== null, 'しまう前の再生位置を読める');
	assert.ok(
		before.endedAt - before.startedAt <= 2500,
		`しまう前の再生位置の読み取りに ${before.endedAt - before.startedAt}ms かかり、しまっていた間の再生を見分けられない`
	);
	assert.ok(
		before.position <= 10,
		`しまう前にもう ${before.position} 秒まで進んでいて、戻すまでに動画が終わりうる`
	);
	await pressAppMenuItem(running.pid, 'ウインドウ', 'しまう');
	const hiddenAt = Date.now();
	// しまっている間の再生時間を測る。
	await sleep(8000);
	const restoredAt = Date.now();
	await jxa(
		`${MAIN_MENU_PROCESS}
		process.windows[0].attributes['AXMinimized'].value = false;`,
		{ pid: running.pid }
	);
	// しまっている間に止まり、戻してから続きが再生されても、位置は進む。しまっていなかった時間に進みうる分を引いて見る。
	// 2秒は、秒の切り捨てと、しまう動きが終わるまでの分
	const after = await waitFor(
		async () => {
			const now = await readPosition(running.pid);
			const advanced = now.position === null ? null : now.position - before.position;
			const visible = (hiddenAt - before.startedAt + (now.endedAt - restoredAt)) / 1000;
			const readMs = [before, now].map((read) => read.endedAt - read.startedAt);
			return { position: now.position, advanced, visible, readMs };
		},
		({ position, advanced, visible }) =>
			position !== null && (position >= CLIP_SECONDS || (advanced >= 5 && advanced > visible + 2)),
		{ label: 'しまっていた間も再生が進んでいる', timeout: 5000 }
	);
	assert.ok(
		after.position < CLIP_SECONDS,
		'動画が終わっていて、しまっていた間の再生を見分けられない'
	);
	await press(running.pid, { role: 'AXButton', name: '閉じる' });
	await waitElement(running.pid, { role: 'AXHeading', name: shareName });
});

scenario('動画の再生中も終了は5秒以内に終わる', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	await withShareWindow(ctx, { video: true });
	const { windowCount } = windowActions(running);
	const tray = labelsFor(await preferredLanguage());
	if ((await windowCount()) === 0) await pressMenuItem(running.pid, tray.appOpen);
	await waitFor(windowCount, (n) => n > 0, { label: 'ウィンドウが開く' });
	await press(running.pid, { role: 'AXLink', name: 'clip.mp4', contains: true });
	await press(running.pid, { role: 'AXButton', name: '再生' });
	await waitElement(running.pid, PLAYED, { label: '再生が進む' });
	const started = Date.now();
	await pressMenuItem(running.pid, tray.quit);
	await waitExit(running.pid, { label: '5秒以内に終了する', timeout: 5000 });
	assert.ok(Date.now() - started < 5000);
});
