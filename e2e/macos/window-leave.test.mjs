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
	activateFinder,
	frontState,
	onScreenWindowCount,
	preferredLanguage,
	pressMenuItem,
	pressSubmenuItem,
	readMenu,
	quit,
	requestTerminate,
	weblavPids,
	waitFor
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { LANGUAGE_NAMES, TRAY_LABELS, labelsFor } from '../lib/tray-labels.mjs';
import { withShareWindow, windowActions } from './fixtures.mjs';

const execFileAsync = promisify(execFile);

const visibleEntries = async (dir) =>
	(await fs.readdir(dir)).filter((name) => !name.startsWith('.'));
const { scenario } = defineScenarios(platform);

scenario(
	'保存していない変更があると、再読み込み・閉じる・終了の前に確かめ、取り消せる',
	async (ctx) => {
		const running = await ctx.launch({ openSetupOnLaunch: true });
		const { shareName } = await withShareWindow(ctx);
		const { windowCount, closeFront } = windowActions(running, shareName);
		const sheetShown = () => panelShown(running.pid);
		const sheetGone = () => sheetShown().then((shown) => !shown);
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
		await pressAppMenuItem(running.pid, '表示', 'ページを再読み込み');
		await press(running.pid, { role: 'AXPopUpButton', name: os.userInfo().username });
		await press(running.pid, { role: 'AXMenuItem', name: '管理ページ' });
		await press(running.pid, { role: 'AXLink', name: 'サイト設定' });
		await typeInto(running.pid, { role: 'AXTextField', name: 'サイト名' }, 'e2e');
		await waitElement(
			running.pid,
			{ role: 'AXTextField', name: 'e2e', contains: true },
			{ label: '入力が入る' }
		);
		const windows = await windowCount();
		// 英語の確認の後に、日本語のメニューでも確認する。
		const tray = labelsFor(await preferredLanguage());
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
			await pressKey(running.pid, 'escape');
			await waitFor(sheetGone, Boolean, { label: '取り消すと確認が閉じる' });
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
		await pressKey(running.pid, 'escape');
		await waitFor(sheetGone, Boolean, { label: '取り消すと確認が閉じる' });

		await closeFront();
		await confirmShown('閉じる確認が出る');
		await pressKey(running.pid, 'escape');
		await waitFor(sheetGone, Boolean, { label: '取り消すと確認が閉じる' });
		assert.equal(await windowCount(), windows, '取り消すとウィンドウは残る');

		await pressAppMenuItem(running.pid, APP_NAME, 'WebLAV を終了');
		await confirmShown('終了の確認が出る');
		await pressKey(running.pid, 'escape');
		await waitFor(sheetGone, Boolean, { label: '取り消すと確認が閉じる' });
		assert.ok((await weblavPids()).includes(running.pid), '取り消すと WebLAV は動いたまま');

		// 後ろにいるときに Dock から終了しても、前に出て確認が見える
		await activateFinder();
		await waitFor(
			() => frontState(running.pid),
			(state) => state.frontPid !== running.pid,
			{ label: 'WebLAV が後ろに回る' }
		);
		await requestTerminate(running.pid);
		await confirmShown('Dock からの終了でも確認が出る');
		await waitFor(
			() => frontState(running.pid),
			(state) => state.frontPid === running.pid,
			{ label: '確認を出すときに前に出る' }
		);
		await pressKey(running.pid, 'escape');
		await waitFor(sheetGone, Boolean, { label: '取り消すと確認が閉じる' });
		assert.ok((await weblavPids()).includes(running.pid), '取り消すと WebLAV は動いたまま');

		// 確認はウィンドウに付くので、しまったウィンドウは戻してから出す (しまったままだと見えずに待ち続ける)。
		// WebLAV が前にいるときも、後ろにいるときも同じ
		for (const behind of [false, true]) {
			const label = behind
				? '後ろにいて、しまったウィンドウでも終了の確認が出る'
				: 'しまったウィンドウでも終了の確認が出る';
			await pressAppMenuItem(running.pid, 'ウインドウ', 'しまう');
			await waitFor(
				() => onScreenWindowCount(running.pid),
				(n) => n === 0,
				{ label: 'ウィンドウをしまう' }
			);
			if (behind) {
				await activateFinder();
				await waitFor(
					() => frontState(running.pid),
					(state) => state.frontPid !== running.pid,
					{ label: 'WebLAV が後ろに回る' }
				);
			}
			await requestTerminate(running.pid);
			await confirmShown(label);
			await waitFor(
				() => onScreenWindowCount(running.pid),
				(n) => n > 0,
				{ label: '確認を出す前にウィンドウが戻る' }
			);
			await waitFor(
				() => frontState(running.pid),
				(state) => state.frontPid === running.pid,
				{ label: '確認を出すときに前に出る' }
			);
			await pressKey(running.pid, 'escape');
			await waitFor(sheetGone, Boolean, { label: '取り消すと確認が閉じる' });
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
		const running = await ctx.launch({ openSetupOnLaunch: true });
		const { folder, shareName } = await withShareWindow(ctx);
		const { windowCount, closeFront, openShare } = windowActions(running, shareName);
		const tray = labelsFor(await preferredLanguage());
		// 中身の無い 16GB のファイル (APFS では場所を取らない)。終わる前に閉じて終了するのに、落とすのに時間がかかる大きさにする
		const big = path.join(folder, 'big.bin');
		const handle = await fs.open(big, 'w');
		await handle.truncate(16 * 1024 ** 3);
		await handle.close();
		const downloadDir = await ctx.work('ops-big');
		// 親の無い確かめの窓は、システムの UserNotificationCenter が出す (rfd の CFUserNotification)。その窓を AX で見て押す
		const notifier = async () =>
			Number(
				(
					await execFileAsync('pgrep', ['-x', 'UserNotificationCenter']).catch(() => ({
						stdout: '0'
					}))
				).stdout
					.trim()
					.split('\n')[0]
			);
		const quitButton = { role: 'AXButton', name: '終了' };
		const alertShown = async () => {
			const pid = await notifier();
			return pid > 0 && (await hasElement(pid, quitButton));
		};
		ctx.defer(async () => {
			// 落ちたときに確かめの窓を残すと、システムの窓が前面を取り続ける (WebLAV を止めても消えない)
			if (await alertShown().catch(() => false))
				await press(await notifier(), { role: 'AXButton', name: 'キャンセル' }).catch(() => {});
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
		await waitFor(
			() => fs.readdir(downloadDir),
			(names) => names.length > 0,
			{ label: 'ダウンロードが始まる' }
		);
		await closeFront();
		await waitFor(windowCount, (n) => n === 0, { label: 'ウィンドウが閉じる' });

		await pressMenuItem(running.pid, tray.quit);
		await waitFor(alertShown, Boolean, { label: '終了の確認が出る' });
		assert.ok(
			await hasElement(await notifier(), {
				role: 'AXStaticText',
				name: 'ダウンロード',
				contains: true
			}),
			'途中のダウンロードも失われると出る'
		);
		await press(await notifier(), { role: 'AXButton', name: 'キャンセル' });
		await waitFor(alertShown, (shown) => !shown, { label: '取り消すと確認が閉じる' });
		assert.ok((await weblavPids()).includes(running.pid), '取り消すと WebLAV は動いたまま');

		await pressMenuItem(running.pid, tray.quit);
		await waitFor(alertShown, Boolean, { label: '終了の確認がまた出る' });
		await press(await notifier(), quitButton);
		// 送っている途中のダウンロードは、サーバーが止まるときに SHUTDOWN_GRACE (10秒) 待ってから打ち切られる (src/server.rs)
		await waitFor(weblavPids, (pids) => !pids.includes(running.pid), {
			label: '終了を選ぶと終わる',
			timeout: 30_000
		});
	}
);

scenario('閉じた後も続けているダウンロードが失敗すると、知らせる', async (ctx) => {
	const running = await ctx.launch({ openSetupOnLaunch: true });
	const { folder, shareName } = await withShareWindow(ctx);
	const { windowCount, openShare } = windowActions(running, shareName);
	const tray = labelsFor(await preferredLanguage());
	const ja = tray === labelsFor('ja');
	// src/tray/embedded.rs の DownloadFinished の文言
	const failed = ja ? 'ダウンロードできませんでした' : 'The download failed';
	// 中身の無いファイル (APFS では場所を取らない)。縮める前に送り終わらない大きさにする。
	// 保存側には実際に書かれるので、空き容量の半分を超えないようにし、それで足りなければ飛ばす
	const { bavail, bsize } = await fs.statfs(folder);
	const size = Math.min(16 * 1024 ** 3, Math.floor((bavail * bsize) / 2));
	if (size < 8 * 1024 ** 3) {
		ctx.t.skip(
			`空き容量が足りない (16GB 以上要る。空きは ${Math.floor((bavail * bsize) / 1024 ** 3)}GB)`
		);
		return;
	}
	const big = path.join(folder, 'big.bin');
	const handle = await fs.open(big, 'w');
	await handle.truncate(size);
	await handle.close();
	const downloadDir = await ctx.work('edges-big');
	// 親の無い知らせの窓は、システムの UserNotificationCenter が出す (rfd の CFUserNotification)
	const notifier = async () =>
		Number(
			(
				await execFileAsync('pgrep', ['-x', 'UserNotificationCenter']).catch(() => ({
					stdout: '0'
				}))
			).stdout
				.trim()
				.split('\n')[0]
		);
	const failedText = { role: 'AXStaticText', name: failed };
	const alertShown = async () => {
		const pid = await notifier();
		return pid > 0 && (await hasElement(pid, failedText));
	};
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
				await press(await notifier(), { role: 'AXButton', name: 'OK' }).catch(() => {});
		}
		await fs.rm(downloadDir, { recursive: true, force: true });
		await fs.rm(big, { force: true });
	});
	await openShare();
	await press(running.pid, { role: 'AXPopUpButton', name: 'big.bin の操作' });
	await press(running.pid, { role: 'AXMenuItem', name: 'ダウンロード' });
	await choosePath(running.pid, downloadDir);
	await waitFor(
		() => visibleEntries(downloadDir),
		(names) => names.length > 0,
		{ label: 'ダウンロードが始まる' }
	);
	await pressAppMenuItem(running.pid, 'ウインドウ', 'ウインドウを閉じる');
	await waitFor(windowCount, (n) => n === 0, { label: 'ウィンドウが閉じる' });

	// 共有フォルダーの中のファイルが、送っている途中で縮む (NAS が切れたときなど)
	const saved = await visibleEntries(downloadDir);
	assert.equal(saved.length, 1, `保存先にはダウンロードの1つだけがある (${saved})`);
	const { size: written } = await fs.stat(path.join(downloadDir, saved[0]));
	assert.ok(written < size, `縮める前はまだ送っている途中 (${written} バイト)`);
	await fs.truncate(big, 1024 * 1024);
	await waitFor(alertShown, Boolean, { label: '失敗の知らせが出る', timeout: 30_000 });
	assert.ok(
		await hasElement(await notifier(), { role: 'AXStaticText', name: 'big.bin' }),
		'ファイルの名前を添える'
	);
	await press(await notifier(), { role: 'AXButton', name: 'OK' });
	await waitFor(alertShown, (shown) => !shown, { label: '知らせを閉じる' });

	// 続けているダウンロードが残っていれば、終了の前に確かめの窓が出て終わらない
	await pressMenuItem(running.pid, tray.quit);
	await waitFor(weblavPids, (pids) => !pids.includes(running.pid), {
		label: '確かめずに終わる',
		timeout: 30_000
	});
	finished = true;
});
