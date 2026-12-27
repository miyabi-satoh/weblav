// macOS のログイン項目との連携を確認する。
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';
import {
	APP,
	platform,
	preferredLanguage,
	pressIcon,
	pressMenuItem,
	quit,
	readLog,
	readMenu,
	removeFromLoginItems,
	sleep,
	waitFor
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { labelsFor } from '../lib/tray-labels.mjs';

const execFileAsync = promisify(execFile);
const { scenario } = defineScenarios(platform);

async function registration(ctx) {
	let running = ctx.running;
	const labels = labelsFor(await preferredLanguage());
	const item = async () =>
		(await readMenu(running.pid)).find((m) => m.title.startsWith(labels.loginItem));
	const settled = (ok = () => true) =>
		waitFor(item, (m) => m?.enabled && ok(m), { label: '押せるようになる' });
	const first = await item();
	assert.ok(first, 'メニューに「ログイン時に起動」がある');
	if (first.title === labels.loginItemNeedsApproval) {
		ctx.t.skip('システム設定で許可が要る状態なので、アプリからは切り替えられない');
		return null;
	}
	const original = await settled();
	ctx.defer(async () => {
		await quit(running);
		running = await ctx.launch({ fresh: false });
		try {
			const now = await settled();
			if (now.checked !== original.checked) await pressMenuItem(running.pid, labels.loginItem);
			const restored = await settled((m) => m.checked === original.checked);
			assert.equal(restored.title, labels.loginItem);
		} finally {
			await quit(running);
		}
	});
	return { running, labels, original, settled };
}

/** オフなら押してオンにする */
async function turnOn({ running, labels, original, settled }) {
	if (original.checked) return;
	await pressMenuItem(running.pid, labels.loginItem);
	await settled((m) => m.checked);
}

/**
 * 一覧から外した後もオンのままだったとき、間を置いてアイコンを押し直した状態をメモに残す。押すたびに OS から読んだ状態か、
 * 読み終わるのが間に合わなかったことがアプリのログに出るので、時刻で突き合わせると、どちらが前の状態のままだったかが分かる
 */
async function noteRepress(ctx, { running, settled }, off) {
	const note = (text) => ctx.note(`${new Date().toISOString()} ${text}`);
	note(`一覧から外した後に押した: ${JSON.stringify(off)}`);
	for (const seconds of [2, 10]) {
		try {
			await sleep(seconds * 1000);
			await pressIcon(running.pid);
			note(`さらに ${seconds} 秒待って押し直した: ${JSON.stringify(await settled())}`);
		} catch (error) {
			note(`押し直した後の状態を読めない: ${error.message}`);
		}
	}
}

scenario('押すと OS の登録が切り替わり、もう一度押すと元に戻る', async (ctx) => {
	await ctx.launch();
	const state = await registration(ctx);
	if (!state) return;
	const { running, labels, original, settled } = state;
	await pressMenuItem(running.pid, labels.loginItem);
	await settled((m) => m.checked === !original.checked);
	await pressMenuItem(running.pid, labels.loginItem);
	await settled((m) => m.checked === original.checked);
});

scenario(
	'システム設定の一覧から外すと、次にメニューを開いたときはオフで出て、押すと登録し直す',
	async (ctx) => {
		await ctx.launch();
		const state = await registration(ctx);
		if (!state) return;
		const { running, labels, settled } = state;
		await turnOn(state);
		await removeFromLoginItems(path.basename(APP));
		// アプリはメニューを開くときに一度だけ OS に聞く。一覧から消えた直後は、OS がまだ前の状態を答えることがある
		await sleep(1000);
		await pressIcon(running.pid);
		const off = await settled();
		if (off.checked || off.title !== labels.loginItem) await noteRepress(ctx, state, off);
		assert.equal(off.checked, false);
		assert.equal(off.title, labels.loginItem);
		await pressMenuItem(running.pid, labels.loginItem);
		await settled((m) => m.checked);
	}
);

/** ログイン項目の問い合わせに答える OS のプロセスを、`STOP` で止めるか `CONT` で動かす。sudo のパスワードは、公開の画像の既定のもの */
const signalLoginItemDaemon = (signal) =>
	execFileAsync('/bin/bash', [
		'-c',
		`echo admin | sudo -S -p '' pkill -${signal} -x backgroundtaskmanagementd`
	]);

scenario('OS の答えが遅れて前の状態で開いても、閉じた後に正しい状態に揃う', async (ctx) => {
	await ctx.launch();
	const state = await registration(ctx);
	if (!state) return;
	const { running, labels, settled } = state;
	await turnOn(state);
	await removeFromLoginItems(path.basename(APP));
	ctx.defer(() => signalLoginItemDaemon('CONT'));
	await signalLoginItemDaemon('STOP');
	const from = (await readLog()).length;
	await pressIcon(running.pid);
	await waitFor(
		readLog,
		(log) => log.slice(from).includes('opened the menu with the previous login item state'),
		{
			label: '前の状態のまま開く'
		}
	);
	assert.equal((await settled()).checked, true);
	await signalLoginItemDaemon('CONT');
	// 押し直さずに読む。押し直すと、そのときの読み取りで揃う
	const off = await settled((m) => !m.checked);
	assert.equal(off.title, labels.loginItem);
	await pressMenuItem(running.pid, labels.loginItem);
	await settled((m) => m.checked);
});
