import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { promisify } from 'node:util';
import { appWindows, press, pressAppMenuItem, waitElement } from '../lib/macos-web.mjs';
import { cancelDialog, createAdmin, pickAndAddRoot, waitFor, weblavPids } from '../lib/macos.mjs';

const execFileAsync = promisify(execFile);

export const windowCount = (running) =>
	appWindows(running.pid).then(
		(windows) => windows.filter((window) => window.subrole === 'AXStandardWindow').length
	);

export async function withAdminWindow(ctx) {
	const running = ctx.running;
	await waitFor(
		() => windowCount(running),
		(count) => count > 0,
		{ label: 'ウィンドウが出る' }
	);
	await createAdmin(running);
	return running;
}

/** 後片付けで、開いたままのフォルダー選択の窓を閉じる。そのときに動いているアプリだけを見る (テストが止めた後は何もしない) */
export function closeDialogOnCleanup(ctx) {
	ctx.defer(async () => {
		const pid = ctx.running?.pid;
		if (pid && (await weblavPids()).includes(pid)) await cancelDialog(pid);
	});
}

export async function withShare(ctx, files = {}) {
	const running = ctx.running;
	const folder = await ctx.work('share');
	for (const [name, contents] of Object.entries(files)) {
		await fs.mkdir(path.dirname(path.join(folder, name)), { recursive: true });
		await fs.writeFile(path.join(folder, name), contents);
	}
	closeDialogOnCleanup(ctx);
	const share = await pickAndAddRoot(running, folder);
	return { folder, share, shareName: path.basename(folder) };
}

export async function mediaFixtures(folder, { photo = false, video = false, zip = false } = {}) {
	if (photo)
		await execFileAsync('ffmpeg', [
			'-v',
			'error',
			'-f',
			'lavfi',
			'-i',
			'testsrc=size=320x240:rate=10',
			'-frames:v',
			'1',
			path.join(folder, 'photo.png')
		]);
	if (video)
		await execFileAsync('ffmpeg', [
			'-v',
			'error',
			'-f',
			'lavfi',
			'-i',
			'testsrc=size=320x240:rate=10',
			'-f',
			'lavfi',
			'-i',
			'sine=frequency=440',
			'-t',
			'30',
			'-pix_fmt',
			'yuv420p',
			'-c:v',
			'libx264',
			'-c:a',
			'aac',
			path.join(folder, 'clip.mp4')
		]);
	if (zip)
		await execFileAsync('zip', [
			'-q',
			'-j',
			path.join(folder, 'archive.zip'),
			path.join(folder, 'note.txt')
		]);
}

export async function openShare(running, shareName) {
	await press(running.pid, { role: 'AXLink', name: 'WebLAV' });
	await press(running.pid, { role: 'AXLink', name: shareName, contains: true });
	await waitElement(running.pid, { role: 'AXHeading', name: shareName });
}

export function windowActions(running, shareName) {
	return {
		windowCount: () => windowCount(running),
		closeFront: () => pressAppMenuItem(running.pid, 'ウインドウ', 'ウインドウを閉じる'),
		openShare: () => openShare(running, shareName)
	};
}

export async function withShareWindow(ctx, files) {
	const running = await withAdminWindow(ctx);
	const state = await withShare(ctx, { 'note.txt': 'hello from weblav e2e' });
	await mediaFixtures(state.folder, files);
	await pressAppMenuItem(running.pid, '表示', 'ページを再読み込み');
	await openShare(running, state.shareName);
	return { ...state, saveDir: await ctx.work('save') };
}
