import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import {
	cleanUp,
	createAdmin,
	launch,
	pickAndAddRoot,
	quit,
	sleep,
	waitFor,
	workDir
} from '../lib/macos.mjs';
import {
	appWindows,
	choosePath,
	click,
	describeWindow,
	hasElement,
	press,
	pressAppMenuItem,
	waitElement
} from '../lib/macos-web.mjs';

const execFileAsync = promisify(execFile);
const jxaEscape = () => execFileAsync('osascript', ['-e', 'tell application "System Events" to key code 53']);
const DUMP = '/private/tmp/claude-501/s/259595585136/scratchpad/e2e-runner/dump.txt';

test.describe('macOS: ウィンドウの中の操作', () => {
	let running;
	let folder;
	let saveDir;
	let shareName;
	const lines = [];
	const dump = async (label) => {
		lines.push(`== ${label}`, JSON.stringify(await appWindows(running.pid)), ...(await describeWindow(running.pid)));
		await fs.writeFile(DUMP, lines.join('\n'));
	};
	const windowCount = () => appWindows(running.pid).then((w) => w.length);
	const closeFront = () => pressAppMenuItem(running.pid, 'ウインドウ', 'ウインドウを閉じる');
	const openShare = async () => {
		await press(running.pid, { role: 'AXLink', name: 'WebLAV' });
		await press(running.pid, { role: 'AXLink', name: shareName, contains: true });
		await waitElement(running.pid, { role: 'AXHeading', name: shareName });
	};

	test.before(async () => {
		folder = await workDir('ops');
		saveDir = await workDir('ops-save');
		shareName = path.basename(folder);
		await fs.writeFile(path.join(folder, 'note.txt'), 'hello from weblav e2e');
		await execFileAsync('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'testsrc=size=320x240:rate=10', '-frames:v', '1', path.join(folder, 'photo.png')]);
		await execFileAsync('zip', ['-q', '-j', path.join(folder, 'archive.zip'), path.join(folder, 'note.txt')]);
		running = await launch({ openSetupOnLaunch: true });
		await waitFor(() => windowCount(), (n) => n > 0, { label: 'ウィンドウが出る' });
		await createAdmin(running);
		await pickAndAddRoot(running, folder);
		await pressAppMenuItem(running.pid, '表示', 'ページを再読み込み');
		await openShare();
	});

	test.after(async () => {
		await cleanUp([
			() => quit(running),
			() => folder && fs.rm(folder, { recursive: true, force: true }),
			() => saveDir && fs.rm(saveDir, { recursive: true, force: true })
		]);
	});

	test('ビューアーの「新しいタブで開く」は、アプリの2つ目のウィンドウで開き、閉じられる', async () => {
		await press(running.pid, { role: 'AXLink', name: 'note.txt', contains: true });
		await press(running.pid, { role: 'AXLink', name: '新しいタブで開きます' });
		await waitFor(windowCount, (n) => n === 2, { label: '2つ目のウィンドウが出る' });
		await waitElement(running.pid, { role: 'AXStaticText', name: 'hello from weblav e2e', contains: true });
		await closeFront();
		await waitFor(windowCount, (n) => n === 1, { label: '2つ目のウィンドウが閉じる' });
		await press(running.pid, { role: 'AXButton', name: '閉じる' });
	});

	test('⌘クリックと中ボタンのクリックは、今のページを残して2つ目のウィンドウで開く', async () => {
		for (const options of [{ command: true }, { button: 'middle' }]) {
			await click(running.pid, { role: 'AXLink', name: 'note.txt', contains: true }, options);
			await waitFor(windowCount, (n) => n === 2, { label: `2つ目のウィンドウが出る ${JSON.stringify(options)}` });
			await closeFront();
			await waitFor(windowCount, (n) => n === 1, { label: '2つ目のウィンドウが閉じる' });
			assert.ok(await hasElement(running.pid, { role: 'AXHeading', name: shareName }), '元のウィンドウは共有のページのまま');
		}
	});

	test('新しいタブで開く先がダウンロードなら、保存の窓だけが出て、空のウィンドウは残らない', async () => {
		await press(running.pid, { role: 'AXLink', name: 'archive.zip', contains: true });
		await choosePath(running.pid, saveDir);
		await waitFor(() => fs.readdir(saveDir), (names) => names.includes('archive.zip'), { label: '保存される' });
		const saved = await fs.readFile(path.join(saveDir, 'archive.zip'));
		assert.deepEqual(saved, await fs.readFile(path.join(folder, 'archive.zip')));
		await sleep(1000);
		assert.equal(await windowCount(), 1);
	});

	test('行の操作の「ダウンロード」は、保存の窓で選んだ所に保存する', async () => {
		await press(running.pid, { role: 'AXPopUpButton', name: 'note.txt の操作' });
		await press(running.pid, { role: 'AXMenuItem', name: 'ダウンロード' });
		await choosePath(running.pid, saveDir);
		await waitFor(() => fs.readdir(saveDir), (names) => names.includes('note.txt'), { label: '保存される' });
		assert.equal(await fs.readFile(path.join(saveDir, 'note.txt'), 'utf8'), 'hello from weblav e2e');
	});

	test('表示メニューの「戻る」「進む」で、ページの履歴を移る', async () => {
		await press(running.pid, { role: 'AXLink', name: 'ホーム' });
		await waitElement(running.pid, { role: 'AXHeading', name: 'ホーム' });
		await pressAppMenuItem(running.pid, '表示', '戻る');
		await waitElement(running.pid, { role: 'AXHeading', name: shareName });
		await pressAppMenuItem(running.pid, '表示', '進む');
		await waitElement(running.pid, { role: 'AXHeading', name: 'ホーム' });
		await pressAppMenuItem(running.pid, '表示', '戻る');
		await waitElement(running.pid, { role: 'AXHeading', name: shareName });
	});

	test('アップロードの「ファイルを選ぶ」で、ファイル選択の窓から選んだファイルを共有に上げる', async () => {
		const source = path.join(saveDir, 'upload-me.txt');
		await fs.writeFile(source, 'uploaded from the window');
		await press(running.pid, { role: 'AXPopUpButton', name: '追加' });
		await press(running.pid, { role: 'AXMenuItem', name: 'アップロード...' });
		await press(running.pid, { role: 'AXButton', name: 'ファイル未選択' });
		await choosePath(running.pid, source);
		await press(running.pid, { role: 'AXButton', name: 'アップロードする' });
		await waitFor(
			() => fs.readFile(path.join(folder, 'upload-me.txt'), 'utf8').catch(() => null),
			(text) => text === 'uploaded from the window',
			{ label: '共有のフォルダーに上がる', timeout: 20_000 }
		);
		await press(running.pid, { role: 'AXButton', name: '閉じる' });
		await waitElement(running.pid, { role: 'AXLink', name: 'upload-me.txt', contains: true });
	});

	test('QR コードの窓の「コピー」で、共有するアドレスがクリップボードに入る', async () => {
		const before = await execFileAsync('pbpaste').then((r) => r.stdout);
		try {
			await execFileAsync('bash', ['-c', 'printf "" | pbcopy']);
			await press(running.pid, { role: 'AXPopUpButton', name: 'このページを共有' });
			await press(running.pid, { role: 'AXMenuItem', name: 'QR コードを表示...' });
			await press(running.pid, { role: 'AXButton', name: 'コピー' });
			const copied = await waitFor(
				() => execFileAsync('pbpaste').then((r) => r.stdout),
				(text) => text.startsWith('http'),
				{ label: 'クリップボードに入る' }
			);
			assert.match(copied, new RegExp(`:${running.port}/shares/`));
			await press(running.pid, { role: 'AXButton', name: 'Close' });
		} finally {
			await execFileAsync('bash', ['-c', 'printf "%s" "$0" | pbcopy', before]);
		}
	});

	test('「ほかのアプリで共有...」で、macOS の共有の窓が出る', async () => {
		await press(running.pid, { role: 'AXPopUpButton', name: 'このページを共有' });
		await press(running.pid, { role: 'AXMenuItem', name: 'ほかのアプリで共有...' });
		await waitElement(running.pid, { role: 'AXPopover' });
		await jxaEscape();
		await waitFor(() => hasElement(running.pid, { role: 'AXPopover' }), (shown) => !shown, { label: '共有の窓が閉じる' });
	});

	test('試し: 画面の作りを読む', async () => {
		try {
			await press(running.pid, { role: 'AXPopUpButton', name: os.userInfo().username });
			await press(running.pid, { role: 'AXMenuItem', name: '管理ページ' });
			await press(running.pid, { role: 'AXLink', name: 'サイト設定' });
			await sleep(2000);
			await dump('settings');
		} finally {
			await dump('end').catch(() => {});
		}
	});
});
