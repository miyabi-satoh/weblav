// ファイルの選択・保存と Finder・共有シートとの連携を確認する。
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import {
	choosePath,
	panelShown,
	closeFinderWindow,
	drag,
	elementCenter,
	moveFrontWindow,
	pointInfo,
	revealInFinder,
	visibleArea,
	hasElement,
	press,
	pressKey,
	waitElement,
	waitFocusWithin
} from '../lib/macos-web.mjs';
import {
	dialogPlace,
	loosenSpeedLimit,
	pickAndAddRoot,
	platform,
	sleep,
	waitFor
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { removeReceivingOnCleanup, withShareWindow, windowActions } from './fixtures.mjs';

const execFileAsync = promisify(execFile);

const { scenario } = defineScenarios(platform);

/** 保存の窓で選んだ `dir` に `name` ができるまで待つ */
const waitSaved = (dir, name, label = '保存される') =>
	waitFor(
		() => fs.readdir(dir),
		(names) => names.includes(name),
		{ label }
	);

/** 共有にした `folder` に、中身が `contents` の `name` が上がるまで待つ */
const waitUploaded = (folder, name, contents) =>
	waitFor(
		() => fs.readFile(path.join(folder, name), 'utf8').catch(() => null),
		(text) => text === contents,
		{ label: '共有のフォルダーに上がる', timeout: 20_000 }
	);

scenario(
	'新しいタブで開く先がダウンロードなら、保存の窓だけが出て、空のウィンドウは残らない',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { folder, shareName, saveDir } = await withShareWindow(ctx, { zip: true });
		const { windowCount } = windowActions(running, shareName);
		await press(running.pid, { role: 'AXLink', name: 'archive.zip', contains: true });
		await choosePath(running.pid, saveDir);
		await waitSaved(saveDir, 'archive.zip');
		const saved = await fs.readFile(path.join(saveDir, 'archive.zip'));
		assert.deepEqual(saved, await fs.readFile(path.join(folder, 'archive.zip')));
		// 遅れて空のウィンドウが出ないことを一定時間見る。
		await sleep(1000);
		assert.equal(await windowCount(), 1);
	}
);

scenario(
	'行の操作の「ダウンロード」は、保存の窓で選んだ所に保存し、終わると知らせる',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { shareName, saveDir } = await withShareWindow(ctx);
		const { windowCount } = windowActions(running, shareName);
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
		await sleep(1000);
		assert.deepEqual((await fs.readdir(saveDir)).sort(), before);
		assert.equal(await windowCount(), windows);
		await press(running.pid, { role: 'AXPopUpButton', name: 'note.txt の操作' });
		await press(running.pid, { role: 'AXMenuItem', name: 'ダウンロード' });
		await choosePath(running.pid, saveDir);
		await waitElement(running.pid, {
			role: 'AXStaticText',
			name: '「note.txt」をダウンロードしました。',
			contains: true
		});
		await waitSaved(saveDir, 'note.txt');
		assert.equal(
			await fs.readFile(path.join(saveDir, 'note.txt'), 'utf8'),
			'hello from weblav e2e'
		);
	}
);

/** `name` の行の「ダウンロード」を押す */
async function downloadRow(running, name) {
	await press(running.pid, { role: 'AXPopUpButton', name: `${name} の操作` });
	await press(running.pid, { role: 'AXMenuItem', name: 'ダウンロード' });
}

/** `file` の頭の `length` 文字 */
async function readHead(file, length) {
	const handle = await fs.open(file);
	try {
		const { buffer } = await handle.read(Buffer.alloc(length), 0, length, 0);
		return buffer.toString();
	} finally {
		await handle.close();
	}
}

scenario(
	'共有を追加した直後でも、保存の窓は「ダウンロード」フォルダーで開き、受けている途中の保存先と同じ名前には番号を付ける',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { folder, shareName } = await withShareWindow(ctx);
		// 本物の「ダウンロード」フォルダーに保存するので、ほかのファイルと重ならない名前にする
		const base = `weblav-e2e-${Date.now()}`;
		const name = `${base}.bin`;
		const downloads = path.join(os.homedir(), 'Downloads');
		const saved = path.join(downloads, name);
		const numbered = path.join(downloads, `${base} (1).bin`);
		ctx.deferAfterStop(async () => {
			for (const file of [saved, numbered]) await fs.rm(file, { force: true });
		});
		removeReceivingOnCleanup(ctx);
		// 1つめを受けている間に、2つめの保存の窓が開く大きさ (VM の中では送る速さを 240Mbit/s に絞ってある)。
		// テキストは圧縮して送られ、すぐに終わるので、.bin にする
		const size = 1024 ** 3;
		await fs.writeFile(path.join(folder, name), 'first');
		await fs.truncate(path.join(folder, name), size);
		await windowActions(running, shareName).openShare();
		// 窓で選ぶと、macOS がこのフォルダーを最後に使った場所として覚える
		await pickAndAddRoot(running, await ctx.work('just-shared'));
		const saveAsSuggested = async () => {
			await downloadRow(running, name);
			await waitFor(() => panelShown(running.pid), Boolean, { label: '保存の窓が出る' });
			await waitFor(
				() => dialogPlace(running.pid),
				(place) => place === 'ダウンロード',
				{ label: '「ダウンロード」フォルダーで開く' }
			);
			await pressKey(running.pid, 'return');
			await waitFor(
				() => panelShown(running.pid),
				(shown) => !shown,
				{ label: '保存の窓が閉じる' }
			);
		};
		// 場所と名前を変えずに保存し、コンテナの中の同じ名前のフォルダーでないことも見る
		await saveAsSuggested();
		const next = path.join(folder, 'next.bin');
		await fs.writeFile(next, 'second');
		await fs.rename(next, path.join(folder, name));
		await saveAsSuggested();
		await waitFor(
			() => fs.readFile(numbered, 'utf8').catch(() => null),
			(text) => text === 'second',
			{ label: '後のものは番号を付けて保存される' }
		);
		// 先のものが終わっていれば、保存先にあるファイルを避けただけになる
		assert.equal(await fs.stat(saved).catch(() => null), null, '先のものは、まだ受けている途中');
		await loosenSpeedLimit(ctx);
		await waitFor(
			() => fs.stat(saved).catch(() => null),
			(stat) => stat !== null,
			{ label: '先のものは元の名前で保存される', timeout: 120_000 }
		);
		assert.equal((await fs.stat(saved)).size, size);
		assert.equal(await readHead(saved, 5), 'first');
	}
);

scenario(
	'保存の窓で「置き換え」を選ぶと、既にあるファイルが新しい内容になり、共有の中の元のファイルを選んでも内容が残る',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { folder, saveDir } = await withShareWindow(ctx);
		const contents = 'hello from weblav e2e';
		const existing = path.join(saveDir, 'note.txt');
		await fs.writeFile(existing, 'old contents, longer than the new ones');
		// 書き写すと、途中で失敗したときに元のファイルを失う。名前の変更で置き換えたことを、ファイルの番号が変わることで見る
		const inode = async (file) => (await fs.stat(file)).ino;
		const old = await inode(existing);
		await downloadRow(running, 'note.txt');
		await choosePath(running.pid, saveDir, { replace: true });
		await waitFor(
			() => fs.readFile(existing, 'utf8'),
			(text) => text === contents,
			{ label: '新しい内容に置き換わる' }
		);
		assert.notEqual(await inode(existing), old, '名前の変更で置き換える');

		const source = path.join(folder, 'note.txt');
		const before = await inode(source);
		await downloadRow(running, 'note.txt');
		await choosePath(running.pid, folder, { replace: true });
		await waitFor(
			() => inode(source),
			(ino) => ino !== before,
			{ label: '元のファイルが置き換わる' }
		);
		assert.equal(await fs.readFile(source, 'utf8'), contents);
	}
);

scenario(
	'同じファイルのダウンロードが重なっても、それぞれ選んだ所に最後まで保存し、途中で別のものを取り消しても続く',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { folder, saveDir, shareName } = await withShareWindow(ctx);
		removeReceivingOnCleanup(ctx);
		const file = path.join(folder, 'same.bin');
		const firstDir = path.join(saveDir, 'first');
		const secondDir = path.join(saveDir, 'second');
		await fs.mkdir(firstDir);
		await fs.mkdir(secondDir);
		// 1つめを受けている間に、2回の保存の窓の操作が終わる大きさ (VM の中では送る速さを 240Mbit/s に絞ってある)
		const size = 2 * 1024 ** 3;
		await fs.writeFile(file, 'first');
		await fs.truncate(file, size);
		await windowActions(running, shareName).openShare();
		await downloadRow(running, 'same.bin');
		await choosePath(running.pid, firstDir);

		// 取り違えを中身で見分けられるよう、同じ名前の別のファイルに替える。1つめは、開いてある元のファイルが送られ続ける
		const next = path.join(folder, 'next.bin');
		await fs.writeFile(next, 'second');
		await fs.rename(next, file);
		await downloadRow(running, 'same.bin');
		await waitFor(() => panelShown(running.pid), Boolean, { label: '保存の窓が出る' });
		await pressKey(running.pid, 'escape');
		await waitFor(
			() => panelShown(running.pid),
			(shown) => !shown,
			{ label: '保存を取り消す' }
		);
		await downloadRow(running, 'same.bin');
		await choosePath(running.pid, secondDir);
		await waitSaved(secondDir, 'same.bin', '後から始めたほうが先に保存される');
		assert.equal(await fs.readFile(path.join(secondDir, 'same.bin'), 'utf8'), 'second');
		assert.deepEqual(await fs.readdir(firstDir), [], '受けている途中のものは、まだ保存先に出ない');
		await loosenSpeedLimit(ctx);

		const saved = path.join(firstDir, 'same.bin');
		await waitFor(
			() => fs.stat(saved).catch(() => null),
			(stat) => stat !== null,
			{ label: '先に始めたほうも保存される', timeout: 180_000 }
		);
		assert.equal((await fs.stat(saved)).size, size);
		assert.equal(await readHead(saved, 5), 'first');
	}
);

scenario(
	'「ダウンロード」を続けて2回押すと、保存の窓が続けて出て、片方を取り消しても、もう片方は保存する',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { saveDir } = await withShareWindow(ctx);
		await press(running.pid, { role: 'AXLink', name: 'note.txt', contains: true });
		await press(running.pid, { role: 'AXLink', name: 'ダウンロード' }, { times: 2 });
		await waitFor(() => panelShown(running.pid), Boolean, { label: '1つめの保存の窓が出る' });
		await pressKey(running.pid, 'escape');
		// 閉じかけの1つめを、2つめと取り違えないため
		await sleep(1000);
		await choosePath(running.pid, saveDir);
		await waitSaved(saveDir, 'note.txt');
		assert.equal(
			await fs.readFile(path.join(saveDir, 'note.txt'), 'utf8'),
			'hello from weblav e2e'
		);
		await sleep(1000);
		assert.equal(await panelShown(running.pid), false, '保存の窓は、押した回数だけ出る');
	}
);

scenario(
	'ビューアーと画像のビューアーの「ダウンロード」は、保存の窓で選んだ所に保存する',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { saveDir } = await withShareWindow(ctx, { photo: true });

		// どちらの保存かを見分けられるよう、別のフォルダーに保存する
		const dir = path.join(saveDir, 'from-viewer');
		const photoDir = path.join(saveDir, 'from-photo-viewer');
		await fs.mkdir(dir, { recursive: true });
		await fs.mkdir(photoDir, { recursive: true });
		await press(running.pid, { role: 'AXLink', name: 'note.txt', contains: true });
		await press(running.pid, { role: 'AXLink', name: 'ダウンロード' });
		await choosePath(running.pid, dir);
		await waitSaved(dir, 'note.txt');
		assert.equal(await fs.readFile(path.join(dir, 'note.txt'), 'utf8'), 'hello from weblav e2e');
		await press(running.pid, { role: 'AXButton', name: '閉じる' });
		await press(running.pid, { role: 'AXLink', name: 'photo.png', contains: true });
		await press(running.pid, { role: 'AXLink', name: 'ダウンロード' });
		await choosePath(running.pid, photoDir);
		await waitSaved(photoDir, 'photo.png', '画像も保存される');
		await pressKey(running.pid, 'escape');
	}
);

scenario(
	'アップロードの「ファイルを選ぶ」で、ファイル選択の窓から選んだファイルを共有に上げる',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { folder, saveDir, shareName } = await withShareWindow(ctx);

		const source = path.join(saveDir, 'upload-me.txt');
		await fs.writeFile(source, 'uploaded from the window');
		await press(running.pid, { role: 'AXPopUpButton', name: `${shareName} の操作` });
		await press(running.pid, { role: 'AXMenuItem', name: 'アップロード...' });
		await press(running.pid, { role: 'AXButton', name: 'ファイル未選択' });
		await choosePath(running.pid, source);
		await press(running.pid, { role: 'AXButton', name: 'アップロード' });
		await waitUploaded(folder, 'upload-me.txt', 'uploaded from the window');
		await press(running.pid, { role: 'AXButton', name: '閉じる' });
		await waitElement(running.pid, { role: 'AXLink', name: 'upload-me.txt', contains: true });
	}
);

/**
 * dropped.txt を Finder から WebLAV の `query` に合う要素へドラッグし、アップロードの窓に並んだら、共有の `folder` に上げる。
 * `landsOn` は、落とす点の要素の並び (`pointInfo` の `chain`) が狙った所かを見る
 */
async function dropFromFinderAndUpload(ctx, { running, folder, query, landsOn }) {
	// 掴む行を取り違えないよう、dropped.txt だけを置いたフォルダーを Finder で開く
	const dropDir = await ctx.work('ops-drop');
	const source = path.join(dropDir, 'dropped.txt');
	await fs.writeFile(source, 'dropped from Finder');
	// Finder を Dock とメニューバーを除いた範囲の左上に、WebLAV をその右に、重ならずに置く
	const area = await visibleArea();
	await moveFrontWindow(running.pid, area.left + 500, area.top + 20);
	const target = await elementCenter(running.pid, query);
	const item = await revealInFinder(source, { x: area.left + 20, y: area.top + 20 });
	ctx.defer(() => closeFinderWindow(item.window));
	ctx.defer(() =>
		press(running.pid, { role: 'AXButton', name: 'キャンセル' }, { timeout: 2000 }).catch(() => {})
	);
	// 掴む点と落とす点が画面の中にあり、それぞれ Finder の dropped.txt の行のアイコン (フォルダーには dropped.txt だけ) と、
	// WebLAV の狙った所に当たるかを先に見る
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
	assert.ok(to.onScreen && to.pid === running.pid && landsOn(to.chain), `落とす点: ${at}`);
	// 合成のドラッグは続けて送ると始まらないことがあるので、届かなければ1回だけ送り直す (haruka と同じ)
	const dropped = { role: 'AXStaticText', name: 'dropped.txt' };
	await drag(item, target);
	if (
		!(await waitFor(() => hasElement(running.pid, dropped), Boolean, {
			label: '落としたファイルが並ぶ',
			timeout: 5000
		}).catch(() => false))
	) {
		// 一覧に落とした後にアップロードの窓が開いていれば、送り直すと窓の方に落ちて、空で開く不具合を見逃す
		if (landsOn((await pointInfo(target)).chain)) await drag(item, target);
		await waitElement(running.pid, dropped, { label: '落としたファイルが並ぶ' });
	}
	await press(running.pid, { role: 'AXButton', name: 'アップロード' });
	await waitUploaded(folder, 'dropped.txt', 'dropped from Finder');
	await press(running.pid, { role: 'AXButton', name: '閉じる' });
}

scenario('Finder からアップロードの窓へドラッグしたファイルを、共有に上げる', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { folder, shareName } = await withShareWindow(ctx);

	await press(running.pid, { role: 'AXPopUpButton', name: `${shareName} の操作` });
	await press(running.pid, { role: 'AXMenuItem', name: 'アップロード...' });
	const query = { role: 'AXButton', name: 'ファイル未選択' };
	await waitElement(running.pid, query);
	await dropFromFinderAndUpload(ctx, {
		running,
		folder,
		query,
		landsOn: (chain) =>
			chain.some(
				(line) =>
					line.includes('ファイルを選ぶか、ここにドロップ') || line.includes('ファイル未選択')
			)
	});
});

scenario(
	'Finder から共有の一覧へドラッグしたファイルを、アップロードの窓に入れて共有に上げる',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { folder } = await withShareWindow(ctx);

		const query = { role: 'AXLink', name: 'note.txt', contains: true };
		await waitElement(running.pid, query);
		await dropFromFinderAndUpload(ctx, {
			running,
			folder,
			query,
			landsOn: (chain) => chain.some((line) => line.includes('note.txt'))
		});
	}
);

scenario('QR コードの窓の「コピー」で、共有するアドレスがクリップボードに入る', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	await withShareWindow(ctx);

	const before = await execFileAsync('pbpaste').then((r) => r.stdout);
	ctx.defer(() => execFileAsync('bash', ['-c', 'printf "%s" "$0" | pbcopy', before]));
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
	await press(running.pid, { role: 'AXButton', name: '閉じる' });
});

scenario('「ほかのアプリで共有...」で、macOS の共有の窓が出る', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	await withShareWindow(ctx);

	await press(running.pid, { role: 'AXPopUpButton', name: 'このページを共有' });
	await press(running.pid, { role: 'AXMenuItem', name: 'ほかのアプリで共有...' });
	await waitElement(running.pid, { role: 'AXPopover' });
	// 閉じるまで Escape を送り直す形にはしない。1回で閉じない不具合があっても通ってしまうため
	await waitFocusWithin(running.pid, { role: 'AXPopover' });
	await pressKey(running.pid, 'escape');
	await waitFor(
		() => hasElement(running.pid, { role: 'AXPopover' }),
		(shown) => !shown,
		{ label: '共有の窓が閉じる' }
	);
});
