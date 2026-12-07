import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import {
	HOME,
	cleanUp,
	createAdmin,
	launch,
	pickAndAddRoot,
	preferredLanguage,
	pressMenuItem,
	quit,
	readLog,
	sleep,
	waitFor,
	weblavPids,
	workDir
} from '../lib/macos.mjs';
import { labelsFor } from '../lib/tray-labels.mjs';
import {
	appWindows,
	choosePath,
	hasElement,
	press,
	pressAppMenuItem,
	waitElement
} from '../lib/macos-web.mjs';

const execFileAsync = promisify(execFile);
const sql = (statement) => execFileAsync('sqlite3', [path.join(HOME, 'weblav.db'), statement]);

/** 確かめ用の WebLAV のログのうち、`texts` を全部含む行の数 */
const logCount = async (...texts) =>
	(await readLog()).split('\n').filter((line) => texts.every((text) => line.includes(text))).length;

/** フォルダーの中の、名前が `.` で始まらないもの (保存の窓や Finder が置く `.DS_Store` を数えない) */
const visibleEntries = async (dir) =>
	(await fs.readdir(dir)).filter((name) => !name.startsWith('.'));

/** 鍵でのログインが効かなかったとみなす間 (src/tray/app_window.rs の LOGIN_RETRY_INTERVAL) */
const LOGIN_RETRY_INTERVAL = 10_000;

test.describe('macOS: ウィンドウの中の入り直し・外へのリンク・ダウンロードの失敗', () => {
	let running;
	let folder;
	let shareName;
	const windowCount = () =>
		appWindows(running.pid).then((w) => w.filter((x) => x.subrole === 'AXStandardWindow').length);
	const reload = () => pressAppMenuItem(running.pid, '表示', 'ページを再読み込み');
	const shareHeading = () => ({ role: 'AXHeading', name: shareName });
	const loginButton = { role: 'AXButton', name: 'ログインする' };
	const openShare = async () => {
		await press(running.pid, { role: 'AXLink', name: 'WebLAV' });
		await press(running.pid, { role: 'AXLink', name: shareName, contains: true });
		await waitElement(running.pid, shareHeading());
	};
	// このコンピューターのユーザーの今のセッションを、全部切る (パスワードを変えたときと同じ。src/auth.rs の session_generation)
	const expireOwnerSessions = () =>
		sql('UPDATE users SET session_generation = session_generation + 1 WHERE is_owner = 1');

	test.before(async () => {
		folder = await workDir('edges');
		shareName = path.basename(folder);
		await fs.writeFile(path.join(folder, 'note.txt'), 'hello from weblav e2e');
		running = await launch({ openSetupOnLaunch: true });
		await waitFor(windowCount, (n) => n > 0, { label: 'ウィンドウが出る' });
		await createAdmin(running);
		await pickAndAddRoot(running, folder);
		await reload();
		await openShare();
	});

	test.after(async () => {
		await cleanUp([
			() => sql('DROP TRIGGER IF EXISTS e2e_drop_new_sessions').catch(() => {}),
			() => quit(running),
			() => folder && fs.rm(folder, { recursive: true, force: true })
		]);
	});

	test('ログインが切れると、ウィンドウの中で入り直し、開いていたページに戻る', async () => {
		await expireOwnerSessions();
		await reload();
		await waitElement(running.pid, shareHeading(), { label: '入り直して共有のページに戻る' });
		assert.equal(await hasElement(running.pid, loginButton), false, 'ログインの画面は出ない');
	});

	test('入り直してもすぐ切れるときは、繰り返さずにログインの画面を出し、間をおけばまた入り直す', async () => {
		const tray = labelsFor(await preferredLanguage());
		const stuck = 'window login did not stick';
		// 前の確認の入り直しから間をあけるため、ウィンドウを開き直す (入り直した時刻はウィンドウごとに持つ)
		await pressAppMenuItem(running.pid, 'ウインドウ', 'ウインドウを閉じる');
		await waitFor(windowCount, (n) => n === 0, { label: 'ウィンドウが閉じる' });
		await pressMenuItem(running.pid, tray.appOpen);
		await waitFor(windowCount, (n) => n === 1, { label: 'ウィンドウが開く' });
		await openShare();
		const before = await logCount(stuck);
		// Cookie を残せないときと同じく、入り直して作ったセッションをすぐ消す
		await sql(
			'CREATE TRIGGER e2e_drop_new_sessions AFTER INSERT ON tower_sessions BEGIN DELETE FROM tower_sessions WHERE id = NEW.id; END'
		);
		try {
			await expireOwnerSessions();
			await reload();
			await waitElement(running.pid, loginButton, { label: 'ログインの画面が出る' });
			const shownAt = Date.now();
			// 記録はファイルに遅れて書かれることがあるので、出るまで待つ
			await waitFor(
				() => logCount(stuck),
				(n) => n >= before + 1,
				{ label: '入り直しが効かなかったと記録する' }
			);
			// 繰り返したかは、ここで見る。入り直しを繰り返していれば、ログインの画面から離れ、記録も増える
			await sleep(3000);
			assert.ok(await hasElement(running.pid, loginButton), 'ログインの画面のまま');
			assert.equal(await logCount(stuck), before + 1, '入り直しを繰り返さない');

			await sql('DROP TRIGGER e2e_drop_new_sessions');
			await sleep(Math.max(0, shownAt + LOGIN_RETRY_INTERVAL + 500 - Date.now()));
			await reload();
			await waitElement(running.pid, shareHeading(), {
				label: '間をおくと、また入り直して共有のページに戻る'
			});
		} finally {
			await sql('DROP TRIGGER IF EXISTS e2e_drop_new_sessions');
		}
	});

	test('閉じた後も続けているダウンロードが失敗すると、知らせる', async (t) => {
		const tray = labelsFor(await preferredLanguage());
		const ja = tray === labelsFor('ja');
		// src/tray/embedded.rs の DownloadFinished の文言
		const failed = ja ? 'ダウンロードできませんでした' : 'The download failed';
		// 中身の無いファイル (APFS では場所を取らない)。縮める前に送り終わらない大きさにする。
		// 保存側には実際に書かれるので、空き容量の半分を超えないようにし、それで足りなければ飛ばす
		const { bavail, bsize } = await fs.statfs(folder);
		const size = Math.min(16 * 1024 ** 3, Math.floor((bavail * bsize) / 2));
		if (size < 8 * 1024 ** 3) {
			t.skip(
				`空き容量が足りない (16GB 以上要る。空きは ${Math.floor((bavail * bsize) / 1024 ** 3)}GB)`
			);
			return;
		}
		const big = path.join(folder, 'big.bin');
		const handle = await fs.open(big, 'w');
		await handle.truncate(size);
		await handle.close();
		const downloadDir = await workDir('edges-big');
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
		try {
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
			running = await launch({ fresh: false, openSetupOnLaunch: true });
			await running.api.login();
			await waitFor(windowCount, (n) => n > 0, { label: 'ウィンドウが開く' });
			finished = true;
		} finally {
			// 途中で落ちたときは、まだ送っていることがある。消すだけだと、終了するまで消したファイルに書き続けるので、先に縮めて終わらせる。
			// 縮めると失敗の知らせが出るので、それも閉じる
			if (!finished) {
				await fs.truncate(big, 0).catch(() => {});
				if (await waitFor(alertShown, Boolean, { timeout: 30_000 }).catch(() => false))
					await press(await notifier(), { role: 'AXButton', name: 'OK' }).catch(() => {});
			}
			await fs.rm(downloadDir, { recursive: true, force: true });
			await fs.rm(big, { force: true });
		}
	});

	test('ウィンドウの中の外へのリンクは、既定のブラウザーで開き、ウィンドウは移らない', async () => {
		// 既定のブラウザーが開く先。開いたタブは自分で閉じる (外から開いたタブは、履歴が1つなのでスクリプトで閉じられる)
		const requests = [];
		const server = http.createServer((req, res) => {
			requests.push(req.url);
			res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
			res.end('<!doctype html><title>weblav e2e</title><script>window.close()</script>');
		});
		await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
		try {
			const url = `http://127.0.0.1:${server.address().port}/weblav-e2e-outside`;
			const opened = () => logCount('opening in the default browser', url);
			const before = await opened();
			await running.api.json('POST', '/contents', {
				json: { type: 'link', title: 'e2e-outside', url }
			});
			const windows = await windowCount();
			await press(running.pid, { role: 'AXLink', name: 'WebLAV' });
			await press(running.pid, { role: 'AXLink', name: 'e2e-outside', contains: true });
			await waitFor(
				() => requests,
				(list) => list.includes('/weblav-e2e-outside'),
				{ label: '既定のブラウザーが開く', timeout: 30_000 }
			);
			assert.equal(await opened(), before + 1, '既定のブラウザーに渡したと記録する');
			assert.equal(await windowCount(), windows, 'アプリのウィンドウは増えない');
			await waitElement(
				running.pid,
				{ role: 'AXHeading', name: 'ホーム' },
				{
					label: 'ウィンドウはホームのまま'
				}
			);
		} finally {
			server.closeAllConnections();
			await new Promise((resolve) => server.close(resolve));
		}
	});
});
