// トレイを出さないデスクトップ (拡張の入っていない素の GNOME) で、ウィンドウだけで使えること。
// Ubuntu の GNOME に入っている AppIndicator の拡張を切って確かめる。Hyprland の VM では飛ばす
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import {
	AUTOSTART_FILE,
	KEY,
	disableTray,
	fileExists,
	platform,
	pressKeys,
	saveAutostart,
	startSecond,
	waitExit,
	waitFor,
	weblavPids
} from '../lib/linux.mjs';
import {
	USER_MENU,
	launchWindow,
	openSiteSettings,
	press,
	waitSwitch,
	waitWindowReady,
	waitWindows
} from '../lib/linux-web.mjs';
import { defineScenarios } from '../lib/scenario.mjs';

const { scenario } = defineScenarios(platform);

scenario(
	'トレイが無くても、ウィンドウだけで、ログイン時に起動を切り替え、閉じて開き直し、終了できる',
	async (ctx) => {
		if (!(await disableTray(ctx))) {
			ctx.t.skip('GNOME でだけ確かめる');
			return;
		}
		await saveAutostart(ctx);
		await fs.rm(AUTOSTART_FILE, { force: true });
		const running = await launchWindow(ctx, { tray: false });

		await openSiteSettings();
		await press(await waitSwitch('Start at login'));
		await waitFor(() => fileExists(AUTOSTART_FILE), Boolean, { label: '.desktop が置かれる' });

		await pressKeys(KEY.ctrl, KEY.w);
		await waitWindows(0);
		assert.ok((await weblavPids()).includes(running.pid), '閉じても動いている');

		await startSecond(ctx);
		await waitWindows(1);
		await waitWindowReady();
		await press(USER_MENU);
		await press({ role: 'menu item', name: 'Quit WebLAV' });
		await waitExit(running.pid);
	}
);
