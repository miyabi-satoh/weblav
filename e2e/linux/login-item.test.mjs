// ログイン時に起動 (src/tray/login_item.rs)。XDG Autostart の .desktop (~/.config/autostart/weblav.desktop) を書く・消す。
// デスクトップの設定で止めた印 (Hidden=true) の付いたものは、オフとして出す
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
	APP,
	AUTOSTART_FILE,
	fileExists,
	pressMenuItem,
	readMenu,
	waitFor,
	platform
} from '../lib/linux.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { TRAY_LABELS } from '../lib/tray-labels.mjs';

const labels = TRAY_LABELS.ja;

/** 「ログイン時に起動」の項目。起動の直後と押した後は、今の状態を読み終えるまで押せないので、押せるようになるまで待つ */
async function loginItem(pid) {
	return waitFor(
		async () => (await readMenu(pid)).find((item) => item.title === labels.loginItem),
		(item) => item?.enabled,
		{ label: '「ログイン時に起動」が押せる' }
	);
}

const { scenario } = defineScenarios(platform);
async function saveAutostart(ctx) {
	const held = await fs.readFile(AUTOSTART_FILE, 'utf8').catch((error) => {
		if (error.code === 'ENOENT') return null;
		throw error;
	});
	ctx.deferAfterStop(async () => {
		if (held === null) await fs.rm(AUTOSTART_FILE, { force: true });
		else {
			await fs.mkdir(path.dirname(AUTOSTART_FILE), { recursive: true });
			await fs.writeFile(AUTOSTART_FILE, held);
		}
	});
}
scenario('押すと、起動する実行ファイルを指す .desktop を置き、もう一度押すと消す', async (ctx) => {
	await saveAutostart(ctx);
	await fs.rm(AUTOSTART_FILE, { force: true });
	const running = await ctx.launch();
	assert.equal((await loginItem(running.pid)).checked, false);

	await pressMenuItem(running.pid, labels.loginItem);
	const text = await waitFor(() => fs.readFile(AUTOSTART_FILE, 'utf8').catch(() => null), Boolean, {
		label: '.desktop が置かれる'
	});
	assert.match(text, new RegExp(`^Exec="${APP}" --background$`, 'm'));
	await waitFor(
		() => loginItem(running.pid),
		(item) => item.checked,
		{ label: 'オンで出る' }
	);

	await pressMenuItem(running.pid, labels.loginItem);
	await waitFor(
		() => fileExists(AUTOSTART_FILE),
		(exists) => !exists,
		{ label: '.desktop が消える' }
	);
});

scenario(
	'デスクトップの設定で止めた印 (Hidden=true) があると、起動し直したときにオフで出て、押すとオンに戻す',
	async (ctx) => {
		await saveAutostart(ctx);
		await fs.mkdir(path.dirname(AUTOSTART_FILE), { recursive: true });
		await fs.writeFile(
			AUTOSTART_FILE,
			`[Desktop Entry]\nType=Application\nName=WebLAV\nExec="${APP}"\nHidden=true\n`
		);
		const running = await ctx.launch();
		assert.equal((await loginItem(running.pid)).checked, false);

		await pressMenuItem(running.pid, labels.loginItem);
		await waitFor(
			() => fs.readFile(AUTOSTART_FILE, 'utf8'),
			(text) => !text.includes('Hidden=true'),
			{ label: '止めた印の無い .desktop に書き直す' }
		);
		await waitFor(
			() => loginItem(running.pid),
			(item) => item.checked,
			{ label: 'オンで出る' }
		);
	}
);
