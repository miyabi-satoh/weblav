// macOS のログイン項目との連携を確認する。
import assert from 'node:assert/strict';
import path from 'node:path';
import {
	APP,
	platform,
	preferredLanguage,
	pressIcon,
	pressMenuItem,
	quit,
	readMenu,
	removeFromLoginItems,
	waitFor
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { labelsFor } from '../lib/tray-labels.mjs';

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
		const { running, labels, original, settled } = state;
		if (!original.checked) {
			await pressMenuItem(running.pid, labels.loginItem);
			await settled((m) => m.checked);
		}
		await removeFromLoginItems(path.basename(APP));
		await pressIcon(running.pid);
		const off = await settled();
		assert.equal(off.checked, false);
		assert.equal(off.title, labels.loginItem);
		await pressMenuItem(running.pid, labels.loginItem);
		await settled((m) => m.checked);
	}
);
