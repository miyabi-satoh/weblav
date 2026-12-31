// ウィンドウを閉じるときの確認とダウンロードの通知を確認する。
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import {
	choosePath,
	panelShown,
	sheetImageCount,
	hasElement,
	press,
	pressAppMenuItem,
	pressKey,
	typeInto,
	waitElement
} from '../lib/macos-web.mjs';
import {
	platform,
	APP_NAME,
	CONTAINER,
	activateFinder,
	frontState,
	onScreenWindowCount,
	pressMenuItem,
	pressSubmenuItem,
	readMenu,
	quit,
	requestTerminate,
	weblavPids,
	waitExit,
	waitFor
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { LANGUAGE_NAMES, TRAY_LABELS } from '../lib/tray-labels.mjs';
import {
	minimizeWindow,
	openSiteSettings,
	trayLabels,
	withShareWindow,
	windowActions
} from './fixtures.mjs';

const execFileAsync = promisify(execFile);

/**
 * 受けている途中のファイル (src/tray/app_window/macos_save.rs)。終わるまで保存先には何もできず、
 * コンテナの一時フォルダーの中に OS が作ったフォルダーで受ける
 */
async function receivingFiles() {
	const tmp = path.join(CONTAINER, 'tmp');
	const names = await fs.readdir(tmp, { recursive: true });
	return names
		.filter((name) => path.basename(name) === 'download')
		.map((name) => path.join(tmp, name));
}

/** 合図で止めたアプリは受けかけのファイルを消さないので、次の確認に残さないよう、アプリを止めた後に消す */
function removeReceivingOnCleanup(ctx) {
	ctx.deferAfterStop(async () => {
		for (const file of await receivingFiles())
			await fs.rm(path.dirname(file), { recursive: true, force: true });
	});
}

const visibleEntries = async (dir) =>
	(await fs.readdir(dir)).filter((name) => !name.startsWith('.'));

const { scenario } = defineScenarios(platform);

/**
 * 終わる前に閉じて終了するのに、落とすのに時間がかかる大きさ。中身の無いファイルにするので、共有の側では場所を取らない。
 * VM の中では送る速さを絞ってあるので (macos-vm/limit-speed.sh)、保存の側にも書き切れないほどは溜まらない
 */
const BIG_SIZE = 6 * 1024 ** 3;

/** `folder` に `BIG_SIZE` のファイル `big.bin` を作り、そのパスを返す */
async function makeBigFile(folder) {
	const big = path.join(folder, 'big.bin');
	const handle = await fs.open(big, 'w');
	await handle.truncate(BIG_SIZE);
	await handle.close();
	return big;
}

/** 親の無い確かめ・知らせの窓を出す、システムの UserNotificationCenter (rfd の CFUserNotification) の番号。窓は AX で見て押す */
async function notifierPid() {
	const { stdout } = await execFileAsync('pgrep', ['-x', 'UserNotificationCenter']).catch(() => ({
		stdout: '0'
	}));
	return Number(stdout.trim().split('\n')[0]);
}

/** 親の無い確かめ・知らせの窓が出ていて、`query` に合う要素があるか */
async function alertHas(query) {
	const pid = await notifierPid();
	return pid > 0 && (await hasElement(pid, query));
}

/** Finder を前面にして、WebLAV を後ろに回す */
async function moveBehindFinder(pid) {
	await activateFinder();
	await waitFor(
		() => frontState(pid),
		(state) => state.frontPid !== pid,
		{ label: 'WebLAV が後ろに回る' }
	);
}

/** 確認を出した WebLAV が前面に出るまで待つ */
const waitConfirmFront = (pid) =>
	waitFor(
		() => frontState(pid),
		(state) => state.frontPid === pid,
		{ label: '確認を出すときに前に出る' }
	);

scenario(
	'保存していない変更があると、再読み込み・閉じる・終了の前に確かめ、取り消せる',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { shareName } = await withShareWindow(ctx);
		const { windowCount, closeFront } = windowActions(running, shareName);
		const sheetShown = () => panelShown(running.pid);
		// 確認はシートだけで出す。macOS 26 のシートの確認にはアイコンが無く、同じ確認を runModal でも出すと、
		// 出た後にアイコン付きの配置へ組み直される (AX の上では、見つけた時点でもう組み直されている)
		const confirmShown = async (label) => {
			await waitFor(sheetShown, Boolean, { label });
			if (Number(os.release().split('.')[0]) >= 25)
				assert.equal(
					await sheetImageCount(running.pid),
					0,
					label + ': アイコン付きの配置に組み直されない'
				);
		};
		const cancelConfirm = async () => {
			await pressKey(running.pid, 'escape');
			await waitFor(sheetShown, (shown) => !shown, { label: '取り消すと確認が閉じる' });
		};
		await openSiteSettings(running);
		await typeInto(running.pid, { role: 'AXTextField', name: 'サイト名' }, 'e2e');
		await waitElement(
			running.pid,
			{ role: 'AXTextField', name: 'e2e', contains: true },
			{ label: '入力が入る' }
		);
		const windows = await windowCount();
		// 英語の確認の後に、日本語のメニューでも確認する。
		const tray = await trayLabels();
		ctx.defer(() => quit(running, { request: false }));
		await pressSubmenuItem(running.pid, tray.language, LANGUAGE_NAMES.en);
		await waitFor(
			() => readMenu(running.pid),
			(items) => items.some((item) => item.title === TRAY_LABELS.en.quit),
			{ label: '英語のメニューが出る' }
		);
		for (const [menu, item, title] of [
			['View', 'Reload Page', 'Reload this page?'],
			['Window', 'Close Window', 'Close this window?']
		]) {
			await pressAppMenuItem(running.pid, menu, item);
			await confirmShown(title);
			await waitElement(running.pid, { role: 'AXStaticText', name: title });
			await cancelConfirm();
		}
		if (await sheetShown()) await pressKey(running.pid, 'escape');
		// 英語に切り替わらずに落ちたときは、戻すものが無い。英語の項目を探して落ちると、元の失敗が隠れる
		const english = (await readMenu(running.pid)).some(
			(item) => item.title === TRAY_LABELS.en.language
		);
		if (english)
			await pressSubmenuItem(running.pid, TRAY_LABELS.en.language, TRAY_LABELS.en.systemLanguage);
		await waitFor(
			() => readMenu(running.pid),
			(items) => items.some((item) => item.title === tray.quit),
			{ label: 'システムの言語に戻る' }
		);

		await pressAppMenuItem(running.pid, '表示', 'ページを再読み込み');
		await confirmShown('再読み込みの確認が出る');
		await cancelConfirm();

		await closeFront();
		await confirmShown('閉じる確認が出る');
		await cancelConfirm();
		assert.equal(await windowCount(), windows, '取り消すとウィンドウは残る');

		await pressAppMenuItem(running.pid, APP_NAME, 'WebLAV を終了');
		await confirmShown('終了の確認が出る');
		await cancelConfirm();
		assert.ok((await weblavPids()).includes(running.pid), '取り消すと WebLAV は動いたまま');

		// 後ろにいるときに Dock から終了しても、前に出て確認が見える
		await moveBehindFinder(running.pid);
		await requestTerminate(running.pid);
		await confirmShown('Dock からの終了でも確認が出る');
		await waitConfirmFront(running.pid);
		await cancelConfirm();
		assert.ok((await weblavPids()).includes(running.pid), '取り消すと WebLAV は動いたまま');

		// 確認はウィンドウに付くので、しまったウィンドウは戻してから出す (しまったままだと見えずに待ち続ける)。
		// WebLAV が前にいるときも、後ろにいるときも同じ
		for (const behind of [false, true]) {
			const label = behind
				? '後ろにいて、しまったウィンドウでも終了の確認が出る'
				: 'しまったウィンドウでも終了の確認が出る';
			await minimizeWindow(running.pid);
			if (behind) await moveBehindFinder(running.pid);
			await requestTerminate(running.pid);
			await confirmShown(label);
			await waitFor(
				() => onScreenWindowCount(running.pid),
				(n) => n > 0,
				{ label: '確認を出す前にウィンドウが戻る' }
			);
			await waitConfirmFront(running.pid);
			await cancelConfirm();
			assert.ok((await weblavPids()).includes(running.pid), '取り消すと WebLAV は動いたまま');
		}

		await pressAppMenuItem(running.pid, 'ヘルプ', 'WebLAV マニュアル');
		await waitFor(windowCount, (n) => n === windows + 1, {
			label: 'マニュアルが別のウィンドウに出る'
		});
		await closeFront();
		await waitFor(windowCount, (n) => n === windows, { label: 'マニュアルを閉じる' });
		await waitElement(
			running.pid,
			{ role: 'AXTextField', name: 'e2e', contains: true },
			{ label: '入力が残る' }
		);
		await closeFront();
		await confirmShown('閉じる確認がまた出る');
		await pressKey(running.pid, 'return');
		await waitFor(windowCount, (n) => n === windows - 1, {
			label: '閉じるを選ぶとウィンドウが閉じる'
		});
	}
);

scenario(
	'閉じた後も続けているダウンロードがあると、メニューバーから終了する前に確かめ、取り消せる',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { folder, shareName } = await withShareWindow(ctx);
		const { windowCount, closeFront, openShare } = windowActions(running, shareName);
		const tray = await trayLabels();
		const big = await makeBigFile(folder);
		const downloadDir = await ctx.work('ops-big');
		removeReceivingOnCleanup(ctx);
		const quitButton = { role: 'AXButton', name: '終了' };
		const alertShown = () => alertHas(quitButton);
		ctx.defer(async () => {
			// 落ちたときに確かめの窓を残すと、システムの窓が前面を取り続ける (WebLAV を止めても消えない)
			if (await alertShown().catch(() => false))
				await press(await notifierPid(), { role: 'AXButton', name: 'キャンセル' }).catch(() => {});
			// 終了の要求を送ると、続けているダウンロードの確かめの窓がまた出るので、合図で止める
			await quit(running, { request: false });
			await fs.rm(downloadDir, { recursive: true, force: true });
			await fs.rm(big, { force: true });
		});
		if ((await windowCount()) === 0) await pressMenuItem(running.pid, tray.appOpen);
		await waitFor(windowCount, (n) => n === 1, { label: 'ウィンドウが開く' });
		await openShare();
		await press(running.pid, { role: 'AXPopUpButton', name: 'big.bin の操作' });
		await press(running.pid, { role: 'AXMenuItem', name: 'ダウンロード' });
		await choosePath(running.pid, downloadDir);
		await waitFor(receivingFiles, (files) => files.length > 0, { label: 'ダウンロードが始まる' });
		await closeFront();
		await waitFor(windowCount, (n) => n === 0, { label: 'ウィンドウが閉じる' });

		await pressMenuItem(running.pid, tray.quit);
		await waitFor(alertShown, Boolean, { label: '終了の確認が出る' });
		assert.ok(
			await hasElement(await notifierPid(), {
				role: 'AXStaticText',
				name: 'ダウンロード',
				contains: true
			}),
			'途中のダウンロードも失われると出る'
		);
		await press(await notifierPid(), { role: 'AXButton', name: 'キャンセル' });
		await waitFor(alertShown, (shown) => !shown, { label: '取り消すと確認が閉じる' });
		assert.ok((await weblavPids()).includes(running.pid), '取り消すと WebLAV は動いたまま');

		await pressMenuItem(running.pid, tray.quit);
		await waitFor(alertShown, Boolean, { label: '終了の確認がまた出る' });
		await press(await notifierPid(), quitButton);
		// 送っている途中のダウンロードは、サーバーが止まるときに SHUTDOWN_GRACE (10秒) 待ってから打ち切られる (src/server.rs)
		await waitExit(running.pid, { label: '終了を選ぶと終わる', timeout: 30_000 });
		assert.deepEqual(await receivingFiles(), [], '受けかけのファイルを残さない');
		assert.deepEqual(await visibleEntries(downloadDir), [], '保存先にも途中のファイルを残さない');
	}
);

scenario('閉じた後も続けているダウンロードが失敗すると、知らせる', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { folder, shareName } = await withShareWindow(ctx);
	const { windowCount, closeFront, openShare } = windowActions(running, shareName);
	const tray = await trayLabels();
	const ja = tray === TRAY_LABELS.ja;
	// src/tray/window_set.rs の download_finished の文言
	const failed = ja ? 'ダウンロードできませんでした' : 'The download failed';
	const big = await makeBigFile(folder);
	const downloadDir = await ctx.work('edges-big');
	removeReceivingOnCleanup(ctx);
	const failedText = { role: 'AXStaticText', name: failed };
	const alertShown = () => alertHas(failedText);
	let finished = false;
	ctx.defer(async () => {
		// 途中で落ちたときは、まだ送っていることがある。消すだけだと、終了するまで消したファイルに書き続けるので、先に縮めて終わらせる。
		// 縮めると失敗の知らせが出るので、それも閉じる
		if (!finished) {
			await fs.truncate(big, 0).catch(() => {});
			if (
				await waitFor(alertShown, Boolean, { label: '失敗の知らせが出る', timeout: 30_000 }).catch(
					() => false
				)
			)
				await press(await notifierPid(), { role: 'AXButton', name: 'OK' }).catch(() => {});
		}
		await fs.rm(downloadDir, { recursive: true, force: true });
		await fs.rm(big, { force: true });
	});
	await openShare();
	await press(running.pid, { role: 'AXPopUpButton', name: 'big.bin の操作' });
	await press(running.pid, { role: 'AXMenuItem', name: 'ダウンロード' });
	await choosePath(running.pid, downloadDir);
	await waitFor(receivingFiles, (files) => files.length > 0, { label: 'ダウンロードが始まる' });
	await closeFront();
	await waitFor(windowCount, (n) => n === 0, { label: 'ウィンドウが閉じる' });

	// 共有フォルダーの中のファイルが、送っている途中で縮む (NAS が切れたときなど)
	const receiving = await receivingFiles();
	assert.equal(receiving.length, 1, `受けている途中のファイルは1つだけ (${receiving})`);
	const { size: written } = await fs.stat(receiving[0]);
	assert.ok(written < BIG_SIZE, `縮める前はまだ送っている途中 (${written} バイト)`);
	await fs.truncate(big, 1024 * 1024);
	await waitFor(alertShown, Boolean, { label: '失敗の知らせが出る', timeout: 30_000 });
	assert.ok(
		await hasElement(await notifierPid(), { role: 'AXStaticText', name: 'big.bin' }),
		'ファイルの名前を添える'
	);
	assert.deepEqual(await receivingFiles(), [], '受けかけのファイルを残さない');
	assert.deepEqual(await visibleEntries(downloadDir), [], '保存先にも途中のファイルを残さない');
	// 窓が出た直後に押しても効かないことがあるので、閉じるまで押す
	await waitFor(
		async () => {
			if (!(await alertShown())) return true;
			await press(await notifierPid(), { role: 'AXButton', name: 'OK' }, { timeout: 1000 }).catch(
				() => {}
			);
			return false;
		},
		Boolean,
		{ label: '知らせを閉じる', interval: 1000, timeout: 20_000 }
	);

	// 続けているダウンロードが残っていれば、終了の前に確かめの窓が出て終わらない
	await pressMenuItem(running.pid, tray.quit);
	await waitExit(running.pid, { label: '確かめずに終わる', timeout: 30_000 });
	finished = true;
});
