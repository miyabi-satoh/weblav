import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import { appWindows, press, pressAppMenuItem, waitElement } from '../lib/macos-web.mjs';
import {
	cancelDialog,
	CONTAINER,
	onScreenWindowCount,
	preferredLanguage,
	waitFor,
	weblavPids
} from '../lib/macos.mjs';
import { TRAY_LABELS, labelsFor } from '../lib/tray-labels.mjs';

const execFileAsync = promisify(execFile);
/** 確かめ用の写真と動画の置き場。ホストで作って VM に送ったもの (../lib/macos-vm.mjs) */
export const MEDIA = path.resolve(import.meta.dirname, '..', '..', 'target', 'e2e-media');

/** ユーザーメニューのボタン */
export const USER_MENU = { role: 'AXPopUpButton', name: os.userInfo().username };

/** トレイのメニューの、OS の表示言語での文言 */
export const trayLabels = async () => labelsFor(await preferredLanguage());

/** `{ ja, en }` の `texts` のうち、トレイの文言 `tray` (`trayLabels`) と同じ言語のもの */
export const inLanguageOf = (tray, texts) => (tray === TRAY_LABELS.ja ? texts.ja : texts.en);

/** 文言 `labels` (`trayLabels`) と違うほうの言語 */
export const otherLanguage = (labels) => (labels === TRAY_LABELS.ja ? 'en' : 'ja');

const windowCount = (running) =>
	appWindows(running.pid).then(
		(windows) => windows.filter((window) => window.subrole === 'AXStandardWindow').length
	);

/** ウィンドウを閉じる項目の、アプリのメニュー (メニューバー) での名前 */
export const CLOSE_WINDOW = {
	ja: { window: 'ウインドウ', close: 'ウインドウを閉じる' },
	en: { window: 'Window', close: 'Close Window' }
};

/** ウィンドウの題 */
export const windowTitles = async (pid) => (await appWindows(pid)).map((window) => window.title);

/** ウィンドウの題の一覧が `ok` を満たすまで待つ */
export const waitTitles = (pid, ok, label) => waitFor(() => windowTitles(pid), ok, { label });

/** ウィンドウが出るまで待つ */
export const waitWindow = (pid) =>
	waitTitles(pid, (titles) => titles.length > 0, 'ウィンドウが出る');

/** アプリのメニューでウィンドウをしまい、画面から消えるまで待つ */
export async function minimizeWindow(pid) {
	await pressAppMenuItem(pid, 'ウインドウ', 'しまう');
	await waitFor(
		() => onScreenWindowCount(pid),
		(n) => n === 0,
		{ label: 'ウィンドウをしまう' }
	);
}

/** ユーザーメニューから、管理ページのサイト設定を開く */
export async function openSiteSettings(running) {
	await press(running.pid, USER_MENU);
	await press(running.pid, { role: 'AXMenuItem', name: '管理ページ' });
	await press(running.pid, { role: 'AXLink', name: 'サイト設定' });
}

/** 共有の一覧の `name` の行の「ダウンロード」を押す */
export async function downloadRow(running, name) {
	await press(running.pid, { role: 'AXPopUpButton', name: `${name} の操作` });
	await press(running.pid, { role: 'AXMenuItem', name: 'ダウンロード' });
}

/** 起動したアプリのウィンドウが出るのを待ってから、管理者を作る */
export async function withAdminWindow(ctx) {
	const running = ctx.running;
	await waitFor(
		() => windowCount(running),
		(count) => count > 0,
		{ label: 'ウィンドウが出る' }
	);
	await running.api.createAdmin();
	return running;
}

/** 後片付けで、開いたままのフォルダー・ファイル選択や保存の窓を閉じる。そのときに動いているアプリだけを見る (テストが止めた後は何もしない) */
export function closeDialogOnCleanup(ctx) {
	ctx.defer(async () => {
		const pid = ctx.running?.pid;
		if (pid && (await weblavPids()).includes(pid)) await cancelDialog(pid);
	});
}

/**
 * 共有を1つ用意する。サンドボックスのアプリは、窓で選んでいないフォルダーを自分のコンテナの中しか読めないので、そこに作って
 * API で足す。フォルダー選択の窓を操作すると1本に数秒かかる。窓とその許可は shares.test.mjs が確かめる
 */
async function withShare(ctx, files = {}) {
	const running = ctx.running;
	const folder = await fs.mkdtemp(path.join(CONTAINER, 'weblav-e2e-share-'));
	ctx.deferAfterStop(() => fs.rm(folder, { recursive: true, force: true }));
	for (const [name, contents] of Object.entries(files)) {
		await fs.mkdir(path.dirname(path.join(folder, name)), { recursive: true });
		await fs.writeFile(path.join(folder, name), contents);
	}
	closeDialogOnCleanup(ctx);
	const share = await running.api.addRoot(folder);
	return { folder, share, shareName: path.basename(folder) };
}

async function mediaFixtures(folder, { photo = false, video = false, zip = false } = {}) {
	if (photo) await fs.copyFile(path.join(MEDIA, 'photo.png'), path.join(folder, 'photo.png'));
	if (video) await fs.copyFile(path.join(MEDIA, 'clip.mp4'), path.join(folder, 'clip.mp4'));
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
		closeFront: () => pressAppMenuItem(running.pid, CLOSE_WINDOW.ja.window, CLOSE_WINDOW.ja.close),
		openShare: () => openShare(running, shareName),
		/** ウィンドウが `count` 個になるまで待つ */
		waitWindows: (count, label) =>
			waitFor(
				() => windowCount(running),
				(n) => n === count,
				{ label }
			)
	};
}

export async function withShareWindow(ctx, files) {
	const running = await withAdminWindow(ctx);
	// 最初のページが出てから共有を足す。先に足すと、最初のページにも共有が並び、読み込み直す前のページを押すことがある
	await waitElement(running.pid, { role: 'AXLink', name: 'WebLAV' });
	const state = await withShare(ctx, { 'note.txt': 'hello from weblav e2e' });
	await mediaFixtures(state.folder, files);
	await pressAppMenuItem(running.pid, '表示', 'ページを再読み込み');
	await openShare(running, state.shareName);
	return { ...state, saveDir: await ctx.work('save') };
}

/**
 * 受けている途中のファイル (src/tray/app_window/macos_save.rs)。終わるまで保存先には何もできず、
 * コンテナの一時フォルダーの中に OS が作ったフォルダーで受ける
 */
export async function receivingFiles() {
	const tmp = path.join(CONTAINER, 'tmp');
	const names = await fs.readdir(tmp, { recursive: true });
	return names
		.filter((name) => path.basename(name) === 'download')
		.map((name) => path.join(tmp, name));
}

/** 合図で止めたアプリは受けかけのファイルを消さないので、次の確認に残さないよう、アプリを止めた後に消す */
export function removeReceivingOnCleanup(ctx) {
	ctx.deferAfterStop(async () => {
		for (const file of await receivingFiles())
			await fs.rm(path.dirname(file), { recursive: true, force: true });
	});
}
