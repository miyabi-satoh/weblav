import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import {
	APP_NAME,
	activateFinder,
	cleanUp,
	createAdmin,
	frontState,
	jxa,
	launch,
	onScreenWindowCount,
	preferredLanguage,
	pressMenuItem,
	pressSubmenuItem,
	readMenu,
	pickAndAddRoot,
	quit,
	readLog,
	requestTerminate,
	sleep,
	weblavPids,
	waitFor,
	workDir
} from '../lib/macos.mjs';
import { LANGUAGE_NAMES, TRAY_LABELS, labelsFor } from '../lib/tray-labels.mjs';
import {
	appWindows,
	choosePath,
	panelShown,
	sheetImageCount,
	click,
	closeFinderWindow,
	countElements,
	describeMenus,
	drag,
	elementCenter,
	elementFrame,
	moveFrontWindow,
	pointInfo,
	revealInFinder,
	visibleArea,
	pressMenu,
	hasElement,
	press,
	pressAppMenuItem,
	pressKey,
	typeInto,
	waitElement
} from '../lib/macos-web.mjs';

const execFileAsync = promisify(execFile);
const jxaEscape = () =>
	execFileAsync('osascript', ['-e', 'tell application "System Events" to key code 53']);

test.describe('macOS: ウィンドウの中の操作', () => {
	let running;
	let folder;
	let saveDir;
	let shareName;
	// 数えるのは普通のウィンドウだけ (共有の窓などが、題の無いウィンドウとして残ることがあるため)
	const windowCount = () =>
		appWindows(running.pid).then((w) => w.filter((x) => x.subrole === 'AXStandardWindow').length);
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
		await execFileAsync('zip', [
			'-q',
			'-j',
			path.join(folder, 'archive.zip'),
			path.join(folder, 'note.txt')
		]);
		running = await launch({ openSetupOnLaunch: true });
		await waitFor(
			() => windowCount(),
			(n) => n > 0,
			{ label: 'ウィンドウが出る' }
		);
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

	test('しまったウィンドウをトレイから開くと入力が残る', async () => {
		const tray = labelsFor(await preferredLanguage());
		await press(running.pid, { role: 'AXPopUpButton', name: os.userInfo().username });
		await press(running.pid, { role: 'AXMenuItem', name: '管理ページ' });
		await press(running.pid, { role: 'AXLink', name: 'サイト設定' });
		try {
			await typeInto(running.pid, { role: 'AXTextField', name: 'サイト名' }, 'e2e-minimized');
			await pressAppMenuItem(running.pid, 'ウインドウ', 'しまう');
			await waitFor(
				() => onScreenWindowCount(running.pid),
				(n) => n === 0,
				{ label: 'ウィンドウをしまう' }
			);
			await pressMenuItem(running.pid, tray.appOpen);
			await waitFor(
				() => onScreenWindowCount(running.pid),
				(n) => n > 0,
				{ label: 'ウィンドウが戻る' }
			);
			await waitElement(
				running.pid,
				{ role: 'AXTextField', name: 'e2e-minimized', contains: true },
				{ label: '入力が残る' }
			);
		} finally {
			// 編集を破棄し、次の試験が使う共有のページに戻す
			if ((await onScreenWindowCount(running.pid)) === 0)
				await pressMenuItem(running.pid, tray.appOpen);
			// 途中で落ちて編集が残っていないときは確かめの窓が出ないので、出なくても先へ進む。
			// ここで落ちると元の失敗が隠れ、後の試験もみな違うページから始まるため
			await pressAppMenuItem(running.pid, '表示', 'ページを再読み込み');
			const asked = await waitFor(() => panelShown(running.pid), Boolean, {
				label: '再読み込みの確認が出る',
				timeout: 3_000
			}).catch(() => false);
			if (asked) {
				await pressKey(running.pid, 'return');
				await waitFor(
					() => panelShown(running.pid),
					(shown) => !shown,
					{ label: '編集を破棄する' }
				);
			}
			await openShare();
		}
	});

	test('表示メニューでページを拡大し、実際のサイズに戻す', async () => {
		const heading = { role: 'AXHeading', name: shareName };
		const original = await elementFrame(running.pid, heading);
		try {
			await pressAppMenuItem(running.pid, '表示', '拡大');
			await waitFor(
				() => elementFrame(running.pid, heading),
				(size) => size.height > original.height,
				{ label: '見出しが大きくなる' }
			);
			await pressAppMenuItem(running.pid, '表示', '縮小');
			await waitFor(
				() => elementFrame(running.pid, heading),
				(size) => size.height === original.height,
				{ label: '縮小で元の大きさに戻る' }
			);
			await pressAppMenuItem(running.pid, '表示', '拡大');
			await waitFor(
				() => elementFrame(running.pid, heading),
				(size) => size.height > original.height,
				{ label: '再び拡大する' }
			);
			await pressAppMenuItem(running.pid, '表示', '実際のサイズ');
			await waitFor(
				() => elementFrame(running.pid, heading),
				(size) => size.height === original.height,
				{ label: '実際のサイズに戻る' }
			);
		} finally {
			await pressAppMenuItem(running.pid, '表示', '実際のサイズ');
		}
	});

	test('ビューアーの「新しいタブで開く」は、アプリの2つ目のウィンドウで開き、閉じられる', async () => {
		await press(running.pid, { role: 'AXLink', name: 'note.txt', contains: true });
		await press(running.pid, { role: 'AXLink', name: '新しいタブで開きます' });
		await waitFor(windowCount, (n) => n === 2, { label: '2つ目のウィンドウが出る' });
		await waitElement(running.pid, {
			role: 'AXStaticText',
			name: 'hello from weblav e2e',
			contains: true
		});
		await closeFront();
		await waitFor(windowCount, (n) => n === 1, { label: '2つ目のウィンドウが閉じる' });
		await press(running.pid, { role: 'AXButton', name: '閉じる' });
	});

	test('⌘クリックと中ボタンのクリックは、今のページを残して2つ目のウィンドウで開く', async () => {
		for (const options of [{ command: true }, { button: 'middle' }]) {
			await click(running.pid, { role: 'AXLink', name: 'note.txt', contains: true }, options);
			await waitFor(windowCount, (n) => n === 2, {
				label: `2つ目のウィンドウが出る ${JSON.stringify(options)}`
			});
			await closeFront();
			await waitFor(windowCount, (n) => n === 1, { label: '2つ目のウィンドウが閉じる' });
			assert.ok(
				await hasElement(running.pid, { role: 'AXHeading', name: shareName }),
				'元のウィンドウは共有のページのまま'
			);
		}
	});

	test('新しいタブで開く先がダウンロードなら、保存の窓だけが出て、空のウィンドウは残らない', async () => {
		await press(running.pid, { role: 'AXLink', name: 'archive.zip', contains: true });
		await choosePath(running.pid, saveDir);
		await waitFor(
			() => fs.readdir(saveDir),
			(names) => names.includes('archive.zip'),
			{ label: '保存される' }
		);
		const saved = await fs.readFile(path.join(saveDir, 'archive.zip'));
		assert.deepEqual(saved, await fs.readFile(path.join(folder, 'archive.zip')));
		await sleep(1000);
		assert.equal(await windowCount(), 1);
	});

	test('行の操作の「ダウンロード」は、保存の窓で選んだ所に保存する', async () => {
		const before = (await fs.readdir(saveDir)).sort();
		const windows = await windowCount();
		await press(running.pid, { role: 'AXPopUpButton', name: 'note.txt の操作' });
		await press(running.pid, { role: 'AXMenuItem', name: 'ダウンロード' });
		await waitFor(() => panelShown(running.pid), Boolean, { label: '保存の窓が出る' });
		await pressKey(running.pid, 'escape');
		await waitFor(
			() => panelShown(running.pid),
			(shown) => !shown,
			{ label: '保存を取り消す' }
		);
		// 取り消した後に遅れて書き出すことも見るため、少し待ってから読む
		await new Promise((resolve) => setTimeout(resolve, 1_000));
		assert.deepEqual((await fs.readdir(saveDir)).sort(), before);
		assert.equal(await windowCount(), windows);
		await press(running.pid, { role: 'AXPopUpButton', name: 'note.txt の操作' });
		await press(running.pid, { role: 'AXMenuItem', name: 'ダウンロード' });
		await choosePath(running.pid, saveDir);
		await waitFor(
			() => fs.readdir(saveDir),
			(names) => names.includes('note.txt'),
			{ label: '保存される' }
		);
		assert.equal(
			await fs.readFile(path.join(saveDir, 'note.txt'), 'utf8'),
			'hello from weblav e2e'
		);
	});

	test('ビューアーと画像のビューアーの「ダウンロード」は、保存の窓で選んだ所に保存する', async () => {
		const dir = path.join(saveDir, 'from-viewer');
		await fs.mkdir(dir, { recursive: true });
		await press(running.pid, { role: 'AXLink', name: 'note.txt', contains: true });
		await press(running.pid, { role: 'AXLink', name: 'ダウンロード' });
		await choosePath(running.pid, dir);
		await waitFor(
			() => fs.readdir(dir),
			(names) => names.includes('note.txt'),
			{ label: '保存される' }
		);
		assert.equal(await fs.readFile(path.join(dir, 'note.txt'), 'utf8'), 'hello from weblav e2e');
		await press(running.pid, { role: 'AXButton', name: '閉じる' });
		await press(running.pid, { role: 'AXLink', name: 'photo.png', contains: true });
		await press(running.pid, { role: 'AXLink', name: 'ダウンロード' });
		await choosePath(running.pid, dir);
		await waitFor(
			() => fs.readdir(dir),
			(names) => names.includes('photo.png'),
			{ label: '画像も保存される' }
		);
		await pressKey(running.pid, 'escape');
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
		await waitFor(
			() => hasElement(running.pid, { role: 'AXPopover' }),
			(shown) => !shown,
			{ label: '共有の窓が閉じる' }
		);
	});

	test('動画は再生でき、全画面表示に入って戻れる', async () => {
		await press(running.pid, { role: 'AXLink', name: 'clip.mp4', contains: true });
		await press(running.pid, { role: 'AXButton', name: '再生' });
		await waitElement(running.pid, { role: 'AXStaticText', name: '0:01' }, { label: '再生が進む' });
		await press(running.pid, { role: 'AXButton', name: '全画面表示' });
		await waitElement(
			running.pid,
			{ role: 'AXButton', name: '全画面表示を終了' },
			{ label: '全画面表示に入る' }
		);
		await sleep(1500);
		await press(running.pid, { role: 'AXButton', name: '全画面表示を終了' });
		await waitElement(
			running.pid,
			{ role: 'AXButton', name: '全画面表示' },
			{ label: '全画面表示から戻る' }
		);
		await sleep(1500);
		await press(running.pid, { role: 'AXButton', name: '閉じる' });
		await waitElement(running.pid, { role: 'AXHeading', name: shareName });
	});

	test('ウィンドウをしまっている間も、動画の再生は続く', async () => {
		await press(running.pid, { role: 'AXLink', name: 'clip.mp4', contains: true });
		await press(running.pid, { role: 'AXButton', name: '再生' });
		await waitElement(running.pid, { role: 'AXStaticText', name: '0:01' }, { label: '再生が進む' });
		await pressAppMenuItem(running.pid, 'ウインドウ', 'しまう');
		await sleep(6000);
		await jxa(
			`const process = Application('System Events').processes.whose({ unixId: args.pid })[0];
		process.windows[0].attributes['AXMinimized'].value = false;`,
			{ pid: running.pid }
		);
		await waitElement(
			running.pid,
			{ role: 'AXStaticText', pattern: '^0:(0[6-9]|[1-2][0-9])$' },
			{ label: 'しまっていた間も再生が進んでいる', timeout: 5000 }
		);
		await press(running.pid, { role: 'AXButton', name: '閉じる' });
		await waitElement(running.pid, { role: 'AXHeading', name: shareName });
	});

	test('Finder からアップロードの窓へドラッグしたファイルを、共有に上げる', async () => {
		// 掴む行を取り違えないよう、dropped.txt だけを置いたフォルダーを Finder で開く
		const dropDir = await workDir('ops-drop');
		const source = path.join(dropDir, 'dropped.txt');
		await fs.writeFile(source, 'dropped from Finder');
		await press(running.pid, { role: 'AXPopUpButton', name: '追加' });
		await press(running.pid, { role: 'AXMenuItem', name: 'アップロード...' });
		await waitElement(running.pid, { role: 'AXButton', name: 'ファイル未選択' });
		// Finder を Dock とメニューバーを除いた範囲の左上に、WebLAV をその右に、重ならずに置く
		const area = await visibleArea();
		await moveFrontWindow(running.pid, area.left + 500, area.top + 20);
		const target = await elementCenter(running.pid, { role: 'AXButton', name: 'ファイル未選択' });
		const item = await revealInFinder(source, { x: area.left + 20, y: area.top + 20 });
		try {
			// 掴む点と落とす点が画面の中にあり、それぞれ Finder の dropped.txt の行のアイコン (フォルダーには dropped.txt だけ) と、
			// WebLAV のアップロードの窓に当たるかを先に見る
			const finderPid = Number(
				(await execFileAsync('pgrep', ['-x', 'Finder'])).stdout.trim().split('\n')[0]
			);
			const from = await pointInfo(item);
			const to = await pointInfo(target);
			const at = JSON.stringify({ item, from, target, to });
			assert.ok(
				from.onScreen &&
					from.pid === finderPid &&
					from.chain[0].startsWith('AXImage') &&
					from.chain.some((line) => line.startsWith('AXRow')) &&
					from.chain.at(-1) === `AXWindow ${item.window}`,
				`掴む点: ${at}`
			);
			assert.ok(
				to.onScreen &&
					to.pid === running.pid &&
					to.chain.some(
						(line) =>
							line.includes('ファイルを選ぶか、ここにドロップ') || line.includes('ファイル未選択')
					),
				`落とす点: ${at}`
			);
			// 合成のドラッグは続けて送ると始まらないことがあるので、届かなければ1回だけ送り直す (haruka と同じ)
			const dropped = { role: 'AXStaticText', name: 'dropped.txt' };
			await drag(item, target);
			if (
				!(await waitFor(() => hasElement(running.pid, dropped), Boolean, { timeout: 5000 }).catch(
					() => false
				))
			) {
				await drag(item, target);
				await waitElement(running.pid, dropped, { label: '落としたファイルが並ぶ' });
			}
			await press(running.pid, { role: 'AXButton', name: 'アップロードする' });
			await waitFor(
				() => fs.readFile(path.join(folder, 'dropped.txt'), 'utf8').catch(() => null),
				(text) => text === 'dropped from Finder',
				{ label: '共有のフォルダーに上がる', timeout: 20_000 }
			);
			await press(running.pid, { role: 'AXButton', name: '閉じる' });
		} finally {
			await press(running.pid, { role: 'AXButton', name: 'キャンセル' }, { timeout: 2000 }).catch(
				() => {}
			);
			await closeFinderWindow(item.window).catch(() => {});
			await fs.rm(dropDir, { recursive: true, force: true });
		}
	});

	test('編集メニューの「検索...」で検索バーが出て、Esc で閉じる', async () => {
		const field = { role: 'AXTextField', subrole: 'AXSearchField' };
		// 選択が無いときも検索に使用する操作で止まらない
		await pressAppMenuItem(running.pid, '編集', '選択部分を検索に使用');
		await pressAppMenuItem(running.pid, '編集', '検索...');
		await waitElement(running.pid, field, { label: '検索バーが出る' });
		await pressAppMenuItem(running.pid, '編集', '検索...');
		// メニューの操作はアプリのイベントの順番を待って効くので、2つ目が出るならその間を置いてから数える
		await new Promise((resolve) => setTimeout(resolve, 1_000));
		assert.equal(await countElements(running.pid, field), 1, '検索欄は1つだけ');
		await typeInto(running.pid, field, 'note', { replace: true });
		await waitElement(
			running.pid,
			{ role: 'AXTextField', subrole: 'AXSearchField', name: 'note' },
			{ label: '検索の語が入る' }
		);
		await sleep(1000);
		assert.ok(
			!(await hasElement(running.pid, { role: 'AXStaticText', name: '0' })),
			'ページの中に見つかる (0 件でない)'
		);
		await pressKey(running.pid, 'escape');
		await waitFor(
			() => hasElement(running.pid, field),
			(shown) => !shown,
			{ label: '検索バーが閉じる' }
		);
	});

	test('右クリックの「リンクを新規ウインドウで開く」は、アプリの2つ目のウィンドウで開く', async () => {
		await click(
			running.pid,
			{ role: 'AXLink', name: 'note.txt', contains: true },
			{ button: 'right' }
		);
		await pressMenu(running.pid, 'リンクを新規ウインドウで開く');
		await waitFor(windowCount, (n) => n === 2, { label: '2つ目のウィンドウが出る' });
		await closeFront();
		await waitFor(windowCount, (n) => n === 1, { label: '2つ目のウィンドウが閉じる' });
	});

	test('右クリックのメニューに、動かない「ダウンロード」の項目が無い', async () => {
		await click(
			running.pid,
			{ role: 'AXLink', name: 'photo.png', contains: true },
			{ button: 'right' }
		);
		const items = await waitFor(
			() => describeMenus(running.pid),
			(lines) => lines.some((line) => line.includes('リンクをコピー')),
			{
				label: '右クリックのメニューが出る'
			}
		);
		await jxaEscape();
		assert.ok(
			!items.some((line) => line.includes('ダウンロード')),
			`メニュー: ${items.join(' / ')}`
		);
	});

	test('埋め込みの動画 (YouTube) は、ウィンドウの中で読み込んで再生し、既定のブラウザーを開かない', async () => {
		const opened = async () =>
			(await readLog())
				.split('\n')
				.filter((line) => line.includes('opening in the default browser'));
		const before = (await opened()).length;
		await running.api.json('POST', '/contents', {
			json: { type: 'link', title: 'e2e-video', url: 'https://www.youtube.com/watch?v=jNQXAC9IVRw' }
		});
		await press(running.pid, { role: 'AXLink', name: 'WebLAV' });
		await press(running.pid, { role: 'AXLink', name: 'e2e-video' });
		await press(
			running.pid,
			{ role: 'AXButton', name: '動画を再生' },
			{ label: '埋め込みのプレイヤーが出る', timeout: 30_000 }
		);
		await sleep(8000);
		assert.deepEqual((await opened()).slice(before), [], '既定のブラウザーに渡したものが無い');
		await press(running.pid, { role: 'AXButton', name: '閉じる' });
		await waitElement(running.pid, { role: 'AXHeading', name: 'ホーム' });
	});

	test('保存していない変更があると、再読み込み・閉じる・終了の前に確かめ、取り消せる', async () => {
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
		// 言語を戻さないと後の試験で日本語のメニューを押せない
		const tray = labelsFor(await preferredLanguage());
		try {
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
		} finally {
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
		}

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
	});

	test('動画の再生中も終了は5秒以内に終わる', async () => {
		const tray = labelsFor(await preferredLanguage());
		if ((await windowCount()) === 0) await pressMenuItem(running.pid, tray.appOpen);
		await waitFor(windowCount, (n) => n > 0, { label: 'ウィンドウが開く' });
		await openShare();
		await press(running.pid, { role: 'AXLink', name: 'clip.mp4', contains: true });
		await press(running.pid, { role: 'AXButton', name: '再生' });
		await waitElement(running.pid, { role: 'AXStaticText', name: '0:01' }, { label: '再生が進む' });
		const started = Date.now();
		await pressMenuItem(running.pid, tray.quit);
		await waitFor(weblavPids, (pids) => !pids.includes(running.pid), {
			label: '5秒以内に終了する',
			timeout: 5000
		});
		assert.ok(Date.now() - started < 5000);
		running = await launch({ fresh: false, openSetupOnLaunch: true });
		await waitFor(windowCount, (n) => n > 0, { label: 'ウィンドウが開く' });
	});

	test('閉じた後も続けているダウンロードがあると、メニューバーから終了する前に確かめ、取り消せる', async () => {
		const tray = labelsFor(await preferredLanguage());
		// 中身の無い 16GB のファイル (APFS では場所を取らない)。終わる前に閉じて終了するのに、落とすのに時間がかかる大きさにする
		const big = path.join(folder, 'big.bin');
		const handle = await fs.open(big, 'w');
		await handle.truncate(16 * 1024 ** 3);
		await handle.close();
		const downloadDir = await workDir('ops-big');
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
		try {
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
		} finally {
			// 落ちたときに確かめの窓を残すと、システムの窓が前面を取り続ける (WebLAV を止めても消えない)
			if (await alertShown().catch(() => false))
				await press(await notifier(), { role: 'AXButton', name: 'キャンセル' }).catch(() => {});
			// 終了の要求を送ると、続けているダウンロードの確かめの窓がまた出るので、合図で止める
			await quit(running, { request: false });
			await fs.rm(downloadDir, { recursive: true, force: true });
			await fs.rm(big, { force: true });
		}
	});
});
