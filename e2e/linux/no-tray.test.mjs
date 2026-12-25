// トレイを出さないデスクトップ (拡張の入っていない素の GNOME) で、ウィンドウだけで使えること。
// Ubuntu の GNOME に入っている AppIndicator の拡張を切って確かめる。Hyprland の VM では飛ばす
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import {
	AUTOSTART_FILE,
	KEY,
	activeWindow,
	appWindows,
	disableTray,
	fileExists,
	platform,
	pressKeys,
	saveAutostart,
	startSecond,
	waitFor,
	weblavPids
} from '../lib/linux.mjs';
import { press, waitElement, waitSwitch } from '../lib/linux-web.mjs';
import { defineScenarios } from '../lib/scenario.mjs';

const USER_MENU = { role: 'combo box', name: os.userInfo().username };

const { scenario } = defineScenarios(platform);

const waitWindows = (count) =>
	waitFor(appWindows, (windows) => windows.length === count, {
		label: `ウィンドウが${count}つになる`
	});

const waitFront = () =>
	waitFor(activeWindow, (w) => w?.app === 'weblav', { label: 'ウィンドウが前面に出る' });

scenario(
	'トレイが無くても、ウィンドウだけで、ログイン時に起動を切り替え、閉じて開き直し、終了できる',
	async (ctx) => {
		if (!(await disableTray(ctx))) {
			ctx.t.skip('GNOME でだけ確かめる');
			return;
		}
		await saveAutostart(ctx);
		await fs.rm(AUTOSTART_FILE, { force: true });
		const running = await ctx.launch({ openWindowOnLaunch: true, onClose: 'ask', tray: false });
		await waitElement(USER_MENU);
		await waitFront();

		await press(USER_MENU);
		await press({ role: 'menu item', name: 'Admin' });
		await press({ role: 'link', name: 'Site settings' });
		await press(await waitSwitch('Start at login'));
		await waitFor(() => fileExists(AUTOSTART_FILE), Boolean, { label: '.desktop が置かれる' });

		await pressKeys(KEY.ctrl, KEY.w);
		await press({ role: 'button', name: 'Keep running' });
		await waitWindows(0);
		assert.ok((await weblavPids()).includes(running.pid), '閉じても動いている');

		await startSecond(ctx);
		await waitWindows(1);
		await waitElement(USER_MENU);
		await waitFront();
		await press(USER_MENU);
		await press({ role: 'menu item', name: 'Quit WebLAV' });
		await waitFor(weblavPids, (pids) => !pids.includes(running.pid), { label: '終了' });
	}
);
