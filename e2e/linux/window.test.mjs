// アプリのウィンドウ (src/tray/app_window/)。中のページはアクセシビリティで読み、キーは本物の入力で押す
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {
	KEY,
	activeWindow,
	appWindows,
	desktopName,
	fileExists,
	openedUrls,
	platform,
	pressKeys,
	pressMenuItem,
	quit,
	sleep,
	typeText,
	waitDialog,
	waitFor,
	waitRestarted,
	weblavPids
} from '../lib/linux.mjs';
import {
	USER_MENU,
	elementSize,
	elementValue,
	elements,
	focus,
	hasElement,
	launchWindow,
	openSiteSettings,
	press,
	waitElement,
	waitWindowReady,
	waitWindows,
	windowSize
} from '../lib/linux-web.mjs';
import { addHtmlPages } from '../lib/common.mjs';
import { mediaFile } from '../lib/media.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { TRAY_LABELS } from '../lib/tray-labels.mjs';

const tray = TRAY_LABELS.ja;
// ページは英語で出る (WebKitGTK は setlocale で決まる言語を使い、VM に日本語のロケールが無い)。窓とメニューは `LANG` で日本語になる
const SITE_NAME = { role: 'entry', name: 'Site name' };

const { scenario } = defineScenarios(platform);

/** ホームか、そのすぐ下のフォルダー (「ダウンロード」など) にある、`name` のファイル */
async function findInHome(name) {
	const home = os.homedir();
	const entries = await fs.readdir(home, { withFileTypes: true });
	const folders = entries.filter((entry) => entry.isDirectory()).map((entry) => entry.name);
	for (const folder of ['.', ...folders]) {
		const file = path.join(home, folder, name);
		if (await fileExists(file)) return file;
	}
	return null;
}

/** 共有を1つ作り、ウィンドウで開く */
async function openShare(ctx, running, files) {
	await running.api.createAdmin();
	const folder = await ctx.work('window');
	for (const [name, text] of Object.entries(files))
		await fs.writeFile(path.join(folder, name), text);
	await running.api.addRoot(folder);
	await pressKeys(KEY.ctrl, KEY.r);
	await press({ role: 'link', name: path.basename(folder) });
	await waitElement({ role: 'heading', name: path.basename(folder) });
	return folder;
}

scenario(
	'パスワードを聞かずに WebLAV を実行しているユーザーで入り、閉じても動き続け、トレイから開き直せる',
	async (ctx) => {
		const running = await launchWindow(ctx);
		await pressKeys(KEY.ctrl, KEY.w);
		await waitWindows(0);
		assert.ok((await weblavPids()).includes(running.pid), '閉じても動いている');
		await pressMenuItem(running.pid, tray.appOpen);
		await waitElement(USER_MENU);
		await pressMenuItem(running.pid, tray.manual);
		await waitWindows(2);
		assert.deepEqual(await openedUrls(), [], 'マニュアルもブラウザーでは開かない');
	}
);

scenario(
	'ユーザーメニューの「WebLAV を再起動」で起動し直し、開いていたウィンドウを開き直す',
	async (ctx) => {
		// 設定のとおりなら開かない形にして、開いていたことが引き継がれるのを見る
		const running = await ctx.launch();
		await pressMenuItem(running.pid, tray.appOpen);
		await waitWindowReady();
		await press(USER_MENU);
		await press({ role: 'menu item', name: 'Restart WebLAV' });
		const next = await waitRestarted(running);
		ctx.defer(() => quit(next));
		await waitWindows(1);
		await waitElement(USER_MENU);
	}
);

scenario('閉じて開き直しても再起動しても、ウィンドウの大きさと拡大率が戻る', async (ctx) => {
	// GNOME は画面いっぱいに近いウィンドウを自動で最大化するので、小さめにする
	const place = { x: 0, y: 0, width: 800, height: 600 };
	const running = await launchWindow(ctx, { windowPlace: place });
	const readWindow = () => waitFor(windowSize, Boolean, { label: 'ウィンドウの大きさを読める' });
	// Hyprland はウィンドウを並べて大きさを決めるので、大きさは GNOME で見る。位置は、Wayland のアプリからは決められない
	if (desktopName() === 'gnome') {
		const { width, height } = await readWindow();
		// 枠とタイトルバーの分だけ大きい
		assert.ok(
			width >= 800 && width < 900 && height >= 600 && height < 700,
			`前の大きさで開く: ${width}×${height}`
		);
	}
	// 拡大率は、いつも見えているボタンの高さで見る
	const buttonSize = () => elementSize(USER_MENU);
	const original = await waitFor(buttonSize, Boolean, { label: 'ボタンの大きさを読める' });
	await pressKeys(KEY.ctrl, KEY.keypadPlus);
	const zoomed = await waitFor(buttonSize, (size) => size?.height > original.height, {
		label: 'ボタンが大きくなる'
	});
	const window = await readWindow();

	const waitRestored = async (when) => {
		await waitWindowReady();
		await waitFor(windowSize, (size) => JSON.stringify(size) === JSON.stringify(window), {
			label: `${when}、大きさ ${JSON.stringify(window)} が戻る`
		});
		await waitFor(buttonSize, (size) => size?.height === zoomed.height, {
			label: `${when}、拡大率が戻る`
		});
	};
	await pressKeys(KEY.ctrl, KEY.w);
	await waitWindows(0);
	await pressMenuItem(running.pid, tray.appOpen);
	await waitRestored('閉じて開き直すと');

	await press(USER_MENU);
	await press({ role: 'menu item', name: 'Restart WebLAV' });
	const next = await waitRestarted(running);
	ctx.defer(() => quit(next));
	await waitRestored('再起動すると');
	await pressKeys(KEY.ctrl, KEY.zero);
	await waitFor(buttonSize, (size) => size?.height === original.height, {
		label: 'Ctrl+0 は、戻した拡大率でなく 100% にする'
	});
});

scenario('保存していない変更があると、閉じる前に確かめ、取り消せる', async (ctx) => {
	await launchWindow(ctx);
	await openSiteSettings();
	await focus(SITE_NAME);
	await typeText('e2e-unsaved');
	await pressKeys(KEY.ctrl, KEY.w);
	await press({ role: 'button', name: 'キャンセル' });
	await sleep(500);
	assert.equal((await appWindows()).length, 1);
	assert.ok(await hasElement(SITE_NAME), '入力の画面に残る');
	await pressKeys(KEY.ctrl, KEY.w);
	await press({ role: 'button', name: '閉じる' });
	await waitWindows(0);
});

scenario('Ctrl+F で検索バーが出て、Esc で閉じる', async (ctx) => {
	await launchWindow(ctx);
	const before = await elements();
	await pressKeys(KEY.ctrl, KEY.f);
	await waitFor(elements, (now) => now.length > before.length, { label: '検索バーが出る' });
	await pressKeys(KEY.esc);
	await waitFor(elements, (now) => now.length === before.length, { label: '検索バーが閉じる' });
});

scenario('保存の窓は「ダウンロード」フォルダーで開き、付けた名前で保存する', async (ctx) => {
	const running = await launchWindow(ctx);
	await openShare(ctx, running, { 'note.txt': 'hello from weblav e2e' });
	const name = `weblav-e2e-${Date.now()}.txt`;
	await press({ role: 'link', name: 'note.txt' });
	await focus({ role: 'link', name: 'Download' });
	const before = await activeWindow();
	await pressKeys(KEY.enter);
	await waitDialog(before);
	// 前面に出た直後は、中身ができる前でキーが落ちることがある
	await sleep(1000);
	// 名前の欄に打つ。違うフォルダーで開いたときも消せるよう、保存した所は名前で探す
	await pressKeys(KEY.ctrl, KEY.a);
	await typeText(name);
	await pressKeys(KEY.enter);
	const saved = await waitFor(() => findInHome(name), Boolean, { label: '選んだ名前で保存される' });
	ctx.defer(() => fs.rm(saved, { force: true }));
	// 「ダウンロード」フォルダーを決めていないデスクトップ (xdg-user-dirs のない Hyprland など) では、ホームで開く
	const { stdout } = spawnSync('xdg-user-dir', ['DOWNLOAD'], { encoding: 'utf8' });
	assert.equal(path.dirname(saved), stdout?.trim() || os.homedir());
	await waitFor(
		() => fs.readFile(saved, 'utf8'),
		(text) => text === 'hello from weblav e2e',
		{ label: '中身も保存される' }
	);
});

scenario(
	'ウィンドウの中の外へのリンクは、既定のブラウザーで開き、ウィンドウは移らない',
	async (ctx) => {
		const running = await launchWindow(ctx);
		// 開いた先は読まないので、待ち受けのない番号でよい (9 などの番号は、WebKitGTK が開くのを断る)
		const url = 'http://127.0.0.1:18399/weblav-e2e';
		const link = { role: 'link', name: 'e2e-outside' };
		await running.api.createAdmin();
		await running.api.json('POST', '/contents', {
			json: { type: 'link', title: link.name, url }
		});
		await pressKeys(KEY.ctrl, KEY.r);
		await press(link);
		await waitFor(openedUrls, (urls) => urls.includes(url), { label: 'ブラウザーに URL が渡る' });
		assert.ok(await hasElement(link));
	}
);

scenario(
	'HTML ページは、アプリの2つ目のウィンドウで開き、スクリプトが動き、中のリンクで移れる',
	async (ctx) => {
		const running = await launchWindow(ctx);
		const folder = await openShare(ctx, running, {});
		await addHtmlPages(running.api, folder, 'e2e-pages');
		await press({ role: 'link', name: 'WebLAV' });
		await press({ role: 'link', name: 'e2e-pages' });
		await waitWindows(2);
		await waitElement({ role: 'heading', name: 'e2e スクリプトが動いた' });
		// Enter は前面のウィンドウに届くので、2つ目が前面に出るのを待つ
		await waitFor(activeWindow, (w) => w?.title === 'weblav e2e', {
			label: '2つ目のウィンドウが前面に出る'
		});
		await press({ role: 'link', name: 'e2e 次へ' });
		await waitElement({ role: 'heading', name: 'e2e 次のページ' });
		assert.equal((await appWindows()).length, 2, '同じウィンドウの中で移る');
		assert.deepEqual(await openedUrls(), [], 'ブラウザーでは開かない');
	}
);

// ページが落ちたときの案内は、ページでなくアプリが作るので、窓とメニューと同じく日本語で出る
const CRASH_PAGE = { role: 'heading', name: 'このページを表示できません' };
const CRASH_LINKS = {
	reload: { role: 'link', name: '再読み込み' },
	home: { role: 'link', name: 'ホームに戻る' }
};
const PLAYER_POSITION = { role: 'slider', name: 'Playback position' };

/** ページを動かすプロセス。VM の中なので、WebKit を使うほかのアプリのものと分けずに扱ってよい */
const pagePids = () =>
	spawnSync('pgrep', ['-f', 'WebKitWebProcess'], { encoding: 'utf8' })
		.stdout.split('\n')
		.filter(Boolean);

/** ページを動かすプロセスを落とす。返すのは、代わりのプロセスが動き始めたかを見る関数 */
function crashPage() {
	const before = pagePids();
	assert.ok(before.length > 0, 'ページを動かすプロセスがある');
	spawnSync('kill', ['-9', ...before]);
	return () => pagePids().some((pid) => !before.includes(pid));
}

/** 読み直しの回数の上限を超えて案内が出るまで落とす。前に落ちてから間があくと、また自動で読み直すので、1回とは限らない */
async function crashUntilNotice(content) {
	for (let count = 0; count < 3; count++) {
		const restarted = crashPage();
		await waitFor(
			async () => (await hasElement(CRASH_PAGE)) || (restarted() && (await hasElement(content))),
			Boolean,
			{ label: '案内か、読み直したページが出る', timeout: 20_000 }
		);
		if (await hasElement(CRASH_PAGE)) return;
	}
	assert.fail('続けて落ちても案内が出ない');
}

scenario(
	'ページを動かすプロセスが落ちると自動で読み直し、続けて落ちると案内を出して、ホームにも元のページにも戻れる',
	async (ctx) => {
		const running = await launchWindow(ctx);
		const folder = await openShare(ctx, running, {});
		const share = { role: 'heading', name: path.basename(folder) };
		for (const count of [1, 2]) {
			const restarted = crashPage();
			await waitFor(restarted, Boolean, { label: `${count} 回目は自動で読み直す` });
			await waitElement(share);
		}
		await crashUntilNotice(share);
		// 遅れて読み直さないことを一定時間見る
		await sleep(3000);
		assert.ok(await hasElement(CRASH_PAGE), '続けて落ちるときは、読み直し続けない');
		const restarted = crashPage();
		await waitFor(restarted, Boolean, { label: '案内のページが落ちても、空のまま残さない' });
		await waitElement(CRASH_PAGE);
		await press(CRASH_LINKS.home);
		await waitWindowReady();
		assert.ok(!(await hasElement(share)), 'ホームに戻る');

		await press({ role: 'link', name: path.basename(folder) });
		await waitElement(share);
		await crashUntilNotice(share);
		await press(CRASH_LINKS.reload);
		await waitElement(share);

		await crashUntilNotice(share);
		await pressKeys(KEY.ctrl, KEY.r);
		await waitElement(share);
	}
);

/** 動画を入れた共有をウィンドウで開き、動画のビューアーを開く */
async function openClip(ctx, running) {
	const folder = await openShare(ctx, running, {});
	await fs.copyFile(mediaFile('clip.mp4'), path.join(folder, 'clip.mp4'));
	await pressKeys(KEY.ctrl, KEY.r);
	await press({ role: 'link', name: 'clip.mp4' });
}

scenario('動画は再生でき、再生位置が進む', async (ctx) => {
	const running = await launchWindow(ctx);
	await openClip(ctx, running);
	await press({ role: 'button', name: 'Play' });
	await waitFor(
		() => elementValue(PLAYER_POSITION),
		(seconds) => seconds >= 1,
		{ label: '再生が進む' }
	);
});

/** `missing` だけが入っていない GStreamer で動かすための環境変数 */
async function gstreamerWithout(ctx, missing) {
	const { stdout } = spawnSync('find', ['/usr/lib', '-path', '*/gstreamer-1.0/*.so'], {
		encoding: 'utf8'
	});
	const plugins = stdout.split('\n').filter(Boolean);
	assert.ok(
		plugins.some((file) => path.basename(file) === missing),
		`${missing} が入っている`
	);
	const folder = await ctx.work('gstreamer');
	for (const file of plugins)
		if (path.basename(file) !== missing)
			await fs.symlink(file, path.join(folder, path.basename(file)));
	return {
		GST_PLUGIN_SYSTEM_PATH_1_0: folder,
		GST_REGISTRY_1_0: path.join(folder, 'registry.bin')
	};
}

scenario(
	'音を出す部品がないコンピューターでは、動画を開いてもページが落ちず、入れ方の案内を出す',
	async (ctx) => {
		const env = await gstreamerWithout(ctx, 'libgstautodetect.so');
		const running = await launchWindow(ctx, { env });
		const before = pagePids();
		await openClip(ctx, running);
		await waitElement({ role: 'link', name: 'See how to install it' });
		assert.deepEqual(pagePids(), before, 'ページを動かすプロセスが落ちない');
	}
);
